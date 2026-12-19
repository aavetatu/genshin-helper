//! Networking crate: 127.0.0.1 Sync HTTP Server with lossless `/poll?since=<seq>`,
//! opt-in LAN Companion HTTP/WebSocket + QR SVG, in-process HoYoLAB dataset sync,
//! non-blocking HD/underground tile providers, and bilingual Pin Guide fetcher.
//!
//! Acyclic dependency: depends ONLY on `gh-core`.

pub mod community_guide;
pub mod community_routes;
pub mod cross_map_service;
pub mod hd_assets;
pub mod hoyolab_sync;
pub mod lan_companion;
#[cfg(target_os = "linux")]
mod linux_peer;
pub mod marker_links;
pub mod pin_guide;
pub mod sync_server;
pub mod update_check;
pub mod wish_validator;

pub use gh_core::traits::{
    ConflictAdvisor, DatasetSyncRunner, DiagnosticService, ServerCallbacks, TileProvider,
    UndergroundOverlaySource,
};

/// gh-net unit tests must listen on loopback and never on the app's real ports. A wildcard bind
/// makes Windows Firewall ask to allow every new test build, and taking over the real port shuts
/// down a GenshinHelper the developer has open. Checked before binding, so nothing listens.
#[cfg(test)]
pub(crate) fn assert_test_listener(host: &str, port: u16, real_port: u16) {
    let loopback = host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    assert!(
        loopback,
        "test server would listen on {host}:{port}: bind 127.0.0.1 so Windows Firewall does not ask \
         to allow each new test build"
    );
    assert_ne!(
        port, real_port,
        "test server would take the app's real port {port} and shut down a running GenshinHelper: \
         use port 0"
    );
}

/// Converts any decoded image to `GrayImage` using OpenCV's exact 15-bit BT.601 fixed-point
/// formula (`0.299R + 0.587G + 0.114B`), matching `gh_cv::image_io::ImageReadMode::Grayscale`.
///
/// NOTE: `image::DynamicImage::to_luma8()` uses BT.709, which diverges up to 23 gray levels on
/// colored map tiles and causes photometric/SIFT mismatches against live game captures.
pub(crate) fn dynamic_image_to_gray_bt601(img: image::DynamicImage) -> image::GrayImage {
    use gh_core::frame::rgb_px_to_gray;
    use image::{DynamicImage, GrayImage};

    match img {
        DynamicImage::ImageLuma8(g) => g,
        DynamicImage::ImageLumaA8(la) => {
            let (w, h) = la.dimensions();
            let gray: Vec<u8> = la.as_raw().as_chunks::<2>().0.iter().map(|px| px[0]).collect();
            GrayImage::from_raw(w, h, gray).expect("LumaA8 -> GrayImage dimensions")
        }
        DynamicImage::ImageRgb8(rgb) => {
            let (w, h) = rgb.dimensions();
            let gray: Vec<u8> = rgb
                .as_raw()
                .as_chunks::<3>()
                .0
                .iter()
                .map(|px| rgb_px_to_gray(px[0], px[1], px[2]))
                .collect();
            GrayImage::from_raw(w, h, gray).expect("Rgb8 -> GrayImage dimensions")
        }
        DynamicImage::ImageRgba8(rgba) => {
            let (w, h) = rgba.dimensions();
            let gray: Vec<u8> = rgba
                .as_raw()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|px| rgb_px_to_gray(px[0], px[1], px[2]))
                .collect();
            GrayImage::from_raw(w, h, gray).expect("Rgba8 -> GrayImage dimensions")
        }
        other => {
            let rgb = other.to_rgb8();
            let (w, h) = rgb.dimensions();
            let gray: Vec<u8> = rgb
                .as_raw()
                .as_chunks::<3>()
                .0
                .iter()
                .map(|px| rgb_px_to_gray(px[0], px[1], px[2]))
                .collect();
            GrayImage::from_raw(w, h, gray).expect("converted Rgb8 -> GrayImage dimensions")
        }
    }
}

/// Zero-DOM streaming Serde parser for HoYoLAB `/v2/map/point/list` payloads shared by
/// `community_routes` and `cross_map_service` (avoids 130–200 MiB `serde_json::Value` spikes).
pub(crate) mod hoyo_pts_stream {
    use serde::Deserialize;
    use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
    use std::fmt;

    fn skip_seq<'de, A: SeqAccess<'de>>(mut seq: A) -> Result<(), A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(())
    }

    fn skip_map<'de, A: MapAccess<'de>>(mut map: A) -> Result<(), A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(())
    }

    pub fn opt_i64_loose<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Option<i64>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("loose i64 or ignored")
            }
            fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
                Ok(Some(v))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
                Ok(i64::try_from(v).ok())
            }
            fn visit_f64<E>(self, _v: f64) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_bool<E>(self, _v: bool) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(v.trim().parse::<i64>().ok())
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
                opt_i64_loose(d)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                skip_seq(seq)?;
                Ok(None)
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                skip_map(map)?;
                Ok(None)
            }
        }
        d.deserialize_any(V)
    }

    pub fn opt_f64_loose<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Option<f64>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("loose f64 or ignored")
            }
            fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
                Ok(Some(v as f64))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
                Ok(Some(v as f64))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> {
                Ok(Some(v))
            }
            fn visit_bool<E>(self, _v: bool) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(v.trim().parse::<f64>().ok())
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
                opt_f64_loose(d)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                skip_seq(seq)?;
                Ok(None)
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                skip_map(map)?;
                Ok(None)
            }
        }
        d.deserialize_any(V)
    }

    fn opt_str_loose<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Option<String>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("optional string")
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(Some(v.to_owned()))
            }
            fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
                Ok(Some(v))
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_bool<E>(self, _v: bool) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_i64<E>(self, _v: i64) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_u64<E>(self, _v: u64) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_f64<E>(self, _v: f64) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                skip_seq(seq)?;
                Ok(None)
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                skip_map(map)?;
                Ok(None)
            }
        }
        d.deserialize_any(V)
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct RawPointGroup {
        #[serde(default, deserialize_with = "opt_i64_loose")]
        pub group_id: Option<i64>,
        #[serde(default, deserialize_with = "opt_i64_loose")]
        pub id: Option<i64>,
        #[serde(default, deserialize_with = "opt_i64_loose")]
        pub floor_id: Option<i64>,
    }

    fn opt_point_group<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<RawPointGroup>, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Option<RawPointGroup>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("optional point_group object")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_bool<E>(self, _v: bool) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_i64<E>(self, _v: i64) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_u64<E>(self, _v: u64) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_f64<E>(self, _v: f64) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_str<E>(self, _v: &str) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                skip_seq(seq)?;
                Ok(None)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut pg = RawPointGroup::default();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "group_id" => pg.group_id = map.next_value_seed(LooseI64Seed)?,
                        "id" => pg.id = map.next_value_seed(LooseI64Seed)?,
                        "floor_id" => pg.floor_id = map.next_value_seed(LooseI64Seed)?,
                        _ => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(Some(pg))
            }
        }
        d.deserialize_any(V)
    }

    fn opt_ext_floor_id<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Option<i64>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("optional ext_attrs_map")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_bool<E>(self, _v: bool) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_i64<E>(self, _v: i64) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_u64<E>(self, _v: u64) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_f64<E>(self, _v: f64) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_str<E>(self, _v: &str) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                skip_seq(seq)?;
                Ok(None)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut fid = None;
                while let Some(key) = map.next_key::<String>()? {
                    if key == "floor_id" {
                        fid = map.next_value_seed(LooseI64Seed)?;
                    } else {
                        let _ = map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(fid)
            }
        }
        d.deserialize_any(V)
    }

    struct LooseI64Seed;
    impl<'de> serde::de::DeserializeSeed<'de> for LooseI64Seed {
        type Value = Option<i64>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            opt_i64_loose(d)
        }
    }

    #[derive(Debug, Default)]
    pub struct RawHoyoPoint {
        pub id: Option<i64>,
        pub label_id: Option<i64>,
        pub x_pos: Option<f64>,
        pub y_pos: Option<f64>,
        pub point_group: Option<RawPointGroup>,
        pub ext_floor_id: Option<i64>,
        pub floor_id: Option<i64>,
    }

    impl<'de> Deserialize<'de> for RawHoyoPoint {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            // Use Field enum to deserialize keys with ZERO heap allocation per key!
            #[derive(Deserialize)]
            #[serde(field_identifier, rename_all = "snake_case")]
            enum Field {
                Id,
                LabelId,
                XPos,
                YPos,
                PointGroup,
                ExtAttrsMap,
                FloorId,
                #[serde(other)]
                Ignore,
            }
            struct FastVisitor;
            impl<'de> Visitor<'de> for FastVisitor {
                type Value = RawHoyoPoint;
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("HoYoLAB point object or ignored")
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                    let mut out = RawHoyoPoint::default();
                    while let Some(field) = map.next_key::<Field>()? {
                        match field {
                            Field::Id => out.id = map.next_value_seed(LooseI64Seed)?,
                            Field::LabelId => out.label_id = map.next_value_seed(LooseI64Seed)?,
                            Field::XPos => out.x_pos = map.next_value_seed(LooseF64Seed)?,
                            Field::YPos => out.y_pos = map.next_value_seed(LooseF64Seed)?,
                            Field::PointGroup => {
                                out.point_group = map.next_value_seed(OptPointGroupSeed)?;
                            }
                            Field::ExtAttrsMap => {
                                out.ext_floor_id = map.next_value_seed(OptExtFloorSeed)?;
                            }
                            Field::FloorId => out.floor_id = map.next_value_seed(LooseI64Seed)?,
                            Field::Ignore => {
                                let _ = map.next_value::<IgnoredAny>()?;
                            }
                        }
                    }
                    Ok(out)
                }
                fn visit_unit<E>(self) -> Result<Self::Value, E> {
                    Ok(RawHoyoPoint::default())
                }
                fn visit_none<E>(self) -> Result<Self::Value, E> {
                    Ok(RawHoyoPoint::default())
                }
                fn visit_bool<E>(self, _v: bool) -> Result<Self::Value, E> {
                    Ok(RawHoyoPoint::default())
                }
                fn visit_i64<E>(self, _v: i64) -> Result<Self::Value, E> {
                    Ok(RawHoyoPoint::default())
                }
                fn visit_u64<E>(self, _v: u64) -> Result<Self::Value, E> {
                    Ok(RawHoyoPoint::default())
                }
                fn visit_f64<E>(self, _v: f64) -> Result<Self::Value, E> {
                    Ok(RawHoyoPoint::default())
                }
                fn visit_str<E>(self, _v: &str) -> Result<Self::Value, E> {
                    Ok(RawHoyoPoint::default())
                }
                fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                    skip_seq(seq)?;
                    Ok(RawHoyoPoint::default())
                }
            }
            d.deserialize_any(FastVisitor)
        }
    }

    struct LooseF64Seed;
    impl<'de> serde::de::DeserializeSeed<'de> for LooseF64Seed {
        type Value = Option<f64>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            opt_f64_loose(d)
        }
    }
    struct OptPointGroupSeed;
    impl<'de> serde::de::DeserializeSeed<'de> for OptPointGroupSeed {
        type Value = Option<RawPointGroup>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            opt_point_group(d)
        }
    }
    struct OptExtFloorSeed;
    impl<'de> serde::de::DeserializeSeed<'de> for OptExtFloorSeed {
        type Value = Option<i64>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            opt_ext_floor_id(d)
        }
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct RawHoyoLabel {
        #[serde(default, deserialize_with = "opt_i64_loose")]
        pub id: Option<i64>,
        #[serde(default, deserialize_with = "opt_str_loose")]
        pub name: Option<String>,
    }

    #[derive(Debug, Default)]
    pub struct RawHoyoData {
        pub point_list: Option<Vec<RawHoyoPoint>>,
        pub label_list: Vec<RawHoyoLabel>,
    }

    impl<'de> Deserialize<'de> for RawHoyoData {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            #[derive(Deserialize)]
            #[serde(field_identifier, rename_all = "snake_case")]
            enum Field {
                PointList,
                LabelList,
                #[serde(other)]
                Ignore,
            }
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = Option<RawHoyoData>;
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("optional data object")
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                    let mut out = RawHoyoData::default();
                    while let Some(field) = map.next_key::<Field>()? {
                        match field {
                            Field::PointList => {
                                out.point_list = map.next_value()?;
                            }
                            Field::LabelList => {
                                if let Some(lbls) = map.next_value::<Option<Vec<RawHoyoLabel>>>()? {
                                    out.label_list = lbls;
                                }
                            }
                            Field::Ignore => {
                                let _ = map.next_value::<IgnoredAny>()?;
                            }
                        }
                    }
                    Ok(Some(out))
                }
                fn visit_unit<E>(self) -> Result<Self::Value, E> {
                    Ok(None)
                }
                fn visit_none<E>(self) -> Result<Self::Value, E> {
                    Ok(None)
                }
                fn visit_bool<E>(self, _v: bool) -> Result<Self::Value, E> {
                    Ok(None)
                }
                fn visit_i64<E>(self, _v: i64) -> Result<Self::Value, E> {
                    Ok(None)
                }
                fn visit_u64<E>(self, _v: u64) -> Result<Self::Value, E> {
                    Ok(None)
                }
                fn visit_f64<E>(self, _v: f64) -> Result<Self::Value, E> {
                    Ok(None)
                }
                fn visit_str<E>(self, _v: &str) -> Result<Self::Value, E> {
                    Ok(None)
                }
                fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                    skip_seq(seq)?;
                    Ok(None)
                }
            }
            Ok(d.deserialize_any(V)?.unwrap_or_default())
        }
    }

    #[derive(Debug, Default)]
    pub struct StreamedHoyoPoints {
        pub retcode: Option<i64>,
        pub point_list: Option<Vec<RawHoyoPoint>>,
        pub label_list: Vec<RawHoyoLabel>,
    }

    impl<'de> Deserialize<'de> for StreamedHoyoPoints {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            #[derive(Deserialize)]
            #[serde(field_identifier, rename_all = "snake_case")]
            enum Field {
                Retcode,
                Data,
                PointList,
                LabelList,
                #[serde(other)]
                Ignore,
            }
            struct PayloadVisitor;
            impl<'de> Visitor<'de> for PayloadVisitor {
                type Value = StreamedHoyoPoints;
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("HoYoLAB point list envelope or array")
                }
                fn visit_seq<A: SeqAccess<'de>>(
                    self,
                    mut seq: A,
                ) -> Result<Self::Value, A::Error> {
                    let mut pts = Vec::new();
                    while let Some(pt) = seq.next_element::<RawHoyoPoint>()? {
                        pts.push(pt);
                    }
                    Ok(StreamedHoyoPoints {
                        retcode: None,
                        point_list: Some(pts),
                        label_list: Vec::new(),
                    })
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                    let mut retcode = None;
                    let mut data_points: Option<Vec<RawHoyoPoint>> = None;
                    let mut data_labels: Vec<RawHoyoLabel> = Vec::new();
                    let mut top_points: Option<Vec<RawHoyoPoint>> = None;
                    let mut top_labels: Vec<RawHoyoLabel> = Vec::new();
                    while let Some(field) = map.next_key::<Field>()? {
                        match field {
                            Field::Retcode => retcode = map.next_value_seed(LooseI64Seed)?,
                            Field::Data => {
                                let d = map.next_value::<RawHoyoData>()?;
                                if d.point_list.is_some() {
                                    data_points = d.point_list;
                                }
                                if !d.label_list.is_empty() {
                                    data_labels = d.label_list;
                                }
                            }
                            Field::PointList => {
                                top_points = map.next_value()?;
                            }
                            Field::LabelList => {
                                if let Some(lbls) = map.next_value::<Option<Vec<RawHoyoLabel>>>()? {
                                    top_labels = lbls;
                                }
                            }
                            Field::Ignore => {
                                let _ = map.next_value::<IgnoredAny>()?;
                            }
                        }
                    }
                    Ok(StreamedHoyoPoints {
                        retcode,
                        point_list: data_points.or(top_points),
                        label_list: if !data_labels.is_empty() {
                            data_labels
                        } else {
                            top_labels
                        },
                    })
                }
            }
            d.deserialize_any(PayloadVisitor)
        }
    }
}

#[cfg(test)]
mod test_listener_guard_tests {
    use super::assert_test_listener;

    #[test]
    fn loopback_on_a_free_port_is_allowed() {
        assert_test_listener("127.0.0.1", 0, 8765);
        assert_test_listener("::1", 40_000, 8765);
        assert_test_listener("localhost", 0, 8766);
    }

    #[test]
    #[should_panic(expected = "Windows Firewall")]
    fn wildcard_bind_is_refused() {
        assert_test_listener("0.0.0.0", 0, 8766);
    }

    #[test]
    #[should_panic(expected = "real port")]
    fn real_app_port_is_refused() {
        assert_test_listener("127.0.0.1", 8765, 8765);
    }
}
