//! `layer.styleRoads` (#6288): a line layer of roads drawn as a road map, each type with its own
//! width, colour, casing and place in the drawing order.
//!
//! It writes an ordinary Unique Values renderer with strokes of its own for each class, so all of
//! it can be edited afterwards and nothing new goes into the project file.

use std::collections::{BTreeMap, BTreeSet};

use rustgis_data::GeometryType;
use rustgis_map::symbology::{Dash, LineCap, LineStroke, OTHER_VALUES};
use rustgis_map::{Layer, Ramp, Renderer, Rgba, Symbol};
use serde_json::{Value, json};

use super::{field_param, layer::end_no_fill_for_new_renderer, need_feature_layer, ps};
use crate::{CmdResult, CommandSpec as C, Session};

/// The fields road types are looked for in when none is named: OpenStreetMap's, Overture Maps' and
/// Geofabrik's.
const FIELDS: [&str; 3] = ["highway", "class", "fclass"];

/// The most values it doesn't know that the answer names.
const MOST_NAMED: usize = 50;

/// The most features looked at for a road type before the style is offered. Of a layer with more,
/// every nth is.
const MOST_LOOKED_AT: usize = 100_000;

/// How much wider a casing is than the line on it, in points.
const CASING: f32 = 1.6;

/// The level the first fill draws at: every casing is under it.
const FIRST_FILL: u8 = 1;

/// One class of roads.
struct Road {
    label: &'static str,
    values: &'static [&'static str],
    /// The line's width in points, without the casing.
    width: f32,
    cased: bool,
    dash: Option<&'static [f32]>,
}

const fn road(label: &'static str, values: &'static [&'static str], width: f32) -> Road {
    Road { label, values, width, cased: false, dash: None }
}

/// The classes, the most important first: it is drawn on top.
const ROADS: [Road; 11] = [
    Road { cased: true, ..road("Motorway", &["motorway", "motorway_link"], 4.2) },
    Road { cased: true, ..road("Trunk road", &["trunk", "trunk_link"], 3.8) },
    Road { cased: true, ..road("Primary road", &["primary", "primary_link"], 3.4) },
    Road { cased: true, ..road("Secondary road", &["secondary", "secondary_link"], 2.8) },
    Road { cased: true, ..road("Tertiary road", &["tertiary", "tertiary_link"], 2.2) },
    road("Local street", &["residential", "unclassified", "living_street", "road"], 1.6),
    road("Service road", &["service", "busway"], 1.0),
    road("Pedestrian street", &["pedestrian"], 1.4),
    Road { dash: Some(&[5.0, 2.5]), ..road("Cycleway", &["cycleway"], 1.0) },
    Road { dash: Some(&[2.5, 2.5]), ..road("Path", &["path", "footway", "steps", "bridleway"], 0.9) },
    Road { dash: Some(&[6.0, 2.5]), ..road("Track", &["track"], 1.1) },
];

/// A palette: a colour for each of [`ROADS`], the casing's, and that of all other values.
struct Palette {
    name: &'static str,
    roads: [[u8; 3]; ROADS.len()],
    casing: [u8; 3],
    other: [u8; 3],
}

/// The palettes, the default first.
const PALETTES: [Palette; 3] = [
    Palette {
        name: "classic",
        roads: [
            [0xD6, 0x54, 0x4B],
            [0xE8, 0x7E, 0x45],
            [0xF2, 0xAE, 0x55],
            [0xF7, 0xD9, 0x7A],
            [0xFF, 0xFF, 0xFF],
            [0x9C, 0xA0, 0xA6],
            [0xB9, 0xBC, 0xC0],
            [0xA9, 0x8F, 0xC2],
            [0x3F, 0x7C, 0xB8],
            [0x8B, 0x69, 0x4C],
            [0xA5, 0x7F, 0x45],
        ],
        casing: [0x6B, 0x6E, 0x73],
        other: [0xC4, 0x5F, 0xA0],
    },
    // Roads as context under a thematic layer: greys that get lighter with the class. The last four
    // share one, darker than a service road's, as thin and dashed lines look paler.
    Palette {
        name: "quiet",
        roads: [
            [0x8E, 0x92, 0x97],
            [0x9A, 0x9E, 0xA3],
            [0xA6, 0xAA, 0xAE],
            [0xB2, 0xB5, 0xB9],
            [0xBE, 0xC1, 0xC4],
            [0xC8, 0xCB, 0xCE],
            [0xD3, 0xD5, 0xD8],
            [0xCD, 0xCF, 0xD2],
            [0xCD, 0xCF, 0xD2],
            [0xCD, 0xCF, 0xD2],
            [0xCD, 0xCF, 0xD2],
        ],
        casing: [0xFF, 0xFF, 0xFF],
        other: [0xD3, 0xD5, 0xD8],
    },
    // For a dark basemap.
    Palette {
        name: "night",
        roads: [
            [0xF0, 0xA8, 0x3C],
            [0xD9, 0x91, 0x45],
            [0xBF, 0x9A, 0x5E],
            [0x9C, 0x93, 0x78],
            [0x84, 0x86, 0x88],
            [0x66, 0x6C, 0x74],
            [0x54, 0x5A, 0x62],
            [0x82, 0x70, 0x98],
            [0x54, 0x8F, 0xBF],
            [0x92, 0x78, 0x5E],
            [0x86, 0x70, 0x50],
        ],
        casing: [0x14, 0x18, 0x1E],
        other: [0xA8, 0x5C, 0x8C],
    },
];

/// The palettes' names.
fn palettes() -> impl Iterator<Item = &'static str> {
    PALETTES.iter().map(|p| p.name)
}

pub(super) fn command() -> C {
    C::new("layer.styleRoads", "Roads by Type", "Style › Drawing", style)
        .roles(&[])
        .effects(crate::policy::Effects::NONE)
        .when(need_feature_layer)
        .params(
            r#"{"layer"?: name|id (a line layer), "field"?: text (the field of road types, with OpenStreetMap's values such as motorway and residential; none: highway (OpenStreetMap), class (Overture Maps) or fclass (Geofabrik), the first that has some), "palette"?: "classic" (default) | "quiet" (greys, for roads that are only context) | "night" (for a dark basemap)} → {field, palette, classes: [{"label", "values": [text]}] (the most important first: drawn on top), other: [text] (values it doesn't know, at most 50 named: drawn as <all other values>), otherCount: how many of them there are, in the features read for the view when it is read in place}; it makes Unique Values classes with strokes of their own, which can be edited like any others"#,
        )
}

/// The place in [`ROADS`] of a value of the field, however it is written.
fn class_of(value: &str) -> Option<usize> {
    let plain = value.trim().to_ascii_lowercase().replace([' ', '-'], "_");
    ROADS.iter().position(|r| r.values.contains(&plain.as_str()))
}

/// The places of the usual fields of road types that a layer has.
pub fn road_fields(l: &Layer) -> Vec<usize> {
    FIELDS.iter().filter_map(|name| l.dataset.field_index(name)).collect()
}

/// Whether the features drawn of a layer have a road type in one of the usual fields, or it has such
/// a field and none of its features has been read yet: whether the app should offer the style.
///
/// It stops at the first road type. Without one it looks at up to [`MOST_LOOKED_AT`] features, some
/// milliseconds on the thread that asks, so the app keeps the answer while the layer is the same.
pub fn has_road_types(l: &Layer) -> bool {
    let features = &l.dataset.features;
    let fields = road_fields(l);
    if fields.is_empty() {
        return false;
    }
    let kept = l.query_rows(&l.dataset);
    let drawn = |row: &usize| kept.as_ref().is_none_or(|k| k.get(*row).copied().unwrap_or(false));
    let count = kept.as_ref().map_or(features.len(), |k| k.iter().filter(|k| **k).count());
    let step = count.div_ceil(MOST_LOOKED_AT).max(1);
    let road = |row: usize| {
        let Some(row) = features.row(row) else { return false };
        fields.iter().any(|field| row.get(*field).is_some_and(|v| class_of(&v.to_string()).is_some()))
    };
    unread(l) || (0..features.len()).filter(drawn).step_by(step).any(road)
}

/// Whether nothing of a layer read in place is here yet: a field's name has to do then.
fn unread(l: &Layer) -> bool {
    l.is_streamed() && l.dataset.features.is_empty()
}

/// The values of a layer's field, as its features have them.
struct Values {
    field: String,
    /// Those of each of [`ROADS`].
    known: Vec<Vec<String>>,
    unknown: Vec<String>,
}

impl Values {
    fn of(l: &Layer, rows: &[bool], field: usize) -> Values {
        let mut found = Values {
            field: l.dataset.fields.get(field).map(|f| f.name.clone()).unwrap_or_default(),
            known: vec![Vec::new(); ROADS.len()],
            unknown: Vec::new(),
        };
        let null = rustgis_data::Value::Null.to_string();
        for value in l.dataset.unique_values(field, rows, usize::MAX) {
            match class_of(&value).and_then(|i| found.known.get_mut(i)) {
                Some(class) => class.push(value),
                None if value != null && !value.trim().is_empty() => found.unknown.push(value),
                None => {}
            }
        }
        found
    }

    fn any(&self) -> bool {
        self.known.iter().any(|v| !v.is_empty())
    }

    /// Of a layer read in place only the view's features are here: the other types get their
    /// classes too, for when they come.
    fn complete(&mut self) {
        for (values, road) in self.known.iter_mut().zip(&ROADS) {
            for v in road.values {
                if !values.iter().any(|known| known == v) {
                    values.push((*v).to_string());
                }
            }
        }
    }
}

/// The field to class by and its values: the one named, or the first of [`FIELDS`] with a road type.
///
/// It reads the field on the thread that asks, as `layer.symbology` does for Unique Values: one
/// short text of each feature, without its shape, and only the distinct ones are kept.
fn field_values(l: &Layer, given: Option<&str>) -> Result<Values, String> {
    let rows = l.visible_rows();
    let nothing_read = unread(l);
    if let Some(name) = given {
        let field = l.dataset.field_index(name).ok_or_else(|| format!("no field named '{name}'"))?;
        let values = Values::of(l, &rows, field);
        if values.any() || nothing_read {
            return Ok(values);
        }
        return Err(format!("no feature of {} has a road type such as motorway or residential in '{}'", l.name, values.field));
    }
    for name in FIELDS {
        let Some(field) = l.dataset.field_index(name) else { continue };
        let values = Values::of(l, &rows, field);
        if values.any() || nothing_read {
            return Ok(values);
        }
    }
    Err(format!("{} has no road types in a field named {}: name the field that has them (\"field\")", l.name, FIELDS.join(", ")))
}

fn rgb([r, g, b]: [u8; 3]) -> Rgba {
    Rgba::rgb(r, g, b)
}

/// The renderer that draws `values` in `palette`.
fn renderer(values: &Values, palette: &Palette, base: Symbol) -> Renderer {
    let line = |color: [u8; 3], width: f32| Symbol { stroke: rgb(color), stroke_width: width, ..base };
    let mut classes = Vec::new();
    let (mut class_labels, mut class_strokes) = (BTreeMap::new(), BTreeMap::new());
    // The last class draws over all other values, and each one before it over the next.
    let levels = (FIRST_FILL + 1..=FIRST_FILL + ROADS.len() as u8).rev();
    for (((road, color), named), level) in ROADS.iter().zip(palette.roads).zip(&values.known).zip(levels) {
        let cap = if road.dash.is_some() { LineCap::Butt } else { LineCap::Round };
        // The line takes its colour and width from the class, so changing those there is enough.
        let fill = LineStroke { level: Some(level), cap, dash: road.dash.and_then(Dash::new), ..Default::default() };
        let casing =
            LineStroke { color: Some(rgb(palette.casing)), width: Some(road.width + CASING), level: Some(0), ..Default::default() };
        let strokes = if road.cased { vec![casing, fill] } else { vec![fill] };
        for value in named {
            classes.push((value.clone(), line(color, road.width)));
            class_labels.insert(value.clone(), road.label.to_string());
            class_strokes.insert(value.clone(), strokes.clone());
        }
    }
    Renderer::Unique {
        field: values.field.clone(),
        classes,
        other: line(palette.other, 1.0),
        ramp: Ramp::Harbour,
        class_labels,
        other_label: None,
        class_strokes,
        other_strokes: vec![LineStroke { level: Some(FIRST_FILL), ..Default::default() }],
        class_fills: BTreeMap::new(),
        other_fills: Vec::new(),
        expression: None,
        keep_order: true,
        off: BTreeSet::new(),
        other_off: false,
        heading: None,
    }
}

fn style(s: &mut Session, p: &Value) -> CmdResult {
    let given = field_param(p, "field")?;
    let palette = match p.get("palette") {
        None | Some(Value::Null) => PALETTES.first(),
        Some(_) => ps(p, "palette").and_then(|name| PALETTES.iter().find(|q| q.name.eq_ignore_ascii_case(name.trim()))),
    }
    .ok_or_else(|| format!("palette is one of {}", palettes().collect::<Vec<_>>().join(", ")))?;
    let id = s.layer_id(p)?;
    let l = s.map().layer(id).ok_or("no such layer")?;
    if l.geometry_type() != GeometryType::Polyline || l.graphics || l.is_raster() {
        return Err("this works on line layers".into());
    }
    let mut values = field_values(l, given)?;
    let (streamed, nothing_read) = (l.is_streamed(), unread(l));
    if streamed {
        values.complete();
    }
    let base = l.renderer.shared_symbol(Symbol::default_for(GeometryType::Polyline, id), GeometryType::Polyline);
    let renderer = renderer(&values, palette, base);
    let name = l.name.clone();

    let l = s.map_mut().layer_mut(id).ok_or("no such layer")?;
    let dropped = end_no_fill_for_new_renderer(l);
    l.renderer = renderer;
    // Casings join under the lines, and a road crosses over a lesser one.
    l.stroke_levels = true;
    super::layer::notify_no_fill_dropped(s, dropped);
    if nothing_read {
        s.notify(
            format!(
                "{name}: none of its features has been read yet, so it isn't known whether '{}' has road types: zoom to it to see. A value that isn't one is drawn as {OTHER_VALUES}",
                values.field
            ),
            false,
        );
    }
    let count = values.unknown.len();
    if count > 0 {
        let mut named = values.unknown.iter().take(5).map(|v| format!("'{v}'")).collect::<Vec<_>>().join(", ");
        if count > 5 {
            named.push_str(&format!(" and {} more", count - 5));
        }
        // Of a layer read in place, those elsewhere aren't counted.
        let of = if streamed { " among the features read for the view" } else { "" };
        s.notify(format!("{name}: {count} road type(s) it doesn't know{of} are drawn as {OTHER_VALUES}: {named}"), false);
    }
    values.unknown.truncate(MOST_NAMED);
    let classes: Vec<Value> =
        ROADS.iter().zip(&values.known).filter(|(_, v)| !v.is_empty()).map(|(road, v)| json!({"label": road.label, "values": v})).collect();
    Ok(json!({"field": values.field, "palette": palette.name, "classes": classes, "other": values.unknown, "otherCount": count}))
}
