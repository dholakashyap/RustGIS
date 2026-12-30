//! `layer.styleRoads`: roads drawn by their type (#6288).

use super::*;
use rustgis_data::{Dataset, Field, FieldType, Geometry, GeometryType, Value as Cell};
use rustgis_geom::Coord;
use rustgis_map::Renderer;
use rustgis_map::symbology::LineStroke;

/// A layer with a line for each value of `field`, one above another.
fn roads(field: &str, values: &[&str]) -> Session {
    let mut ds =
        Dataset::new("roads", GeometryType::Polyline, vec![Field::new("name", FieldType::Text), Field::new(field, FieldType::Text)]);
    for (i, v) in values.iter().enumerate() {
        let y = i as f64 / 100.0;
        ds.push(
            Some(Geometry::Line(vec![vec![Coord::new(0.0, y), Coord::new(1.0, y)]])),
            vec![Cell::Text("A".into()), Cell::Text((*v).into())],
        );
    }
    let mut s = Session::new(Project::default());
    let id = s.map_mut().add_dataset(ds);
    s.active_layer = Some(id);
    s
}

fn layer(s: &Session) -> &rustgis_map::Layer {
    s.map().layer_by_name("roads").unwrap()
}

/// Class values with their legend label, in the order listed.
fn labels(s: &Session) -> Vec<(String, String)> {
    let Renderer::Unique { classes, class_labels, .. } = &layer(s).renderer else { panic!("not Unique Values") };
    classes.iter().map(|(v, _)| (v.clone(), class_labels.get(v).cloned().unwrap_or_default())).collect()
}

fn strokes(s: &Session, value: &str) -> Vec<LineStroke> {
    let Renderer::Unique { class_strokes, .. } = &layer(s).renderer else { panic!("not Unique Values") };
    class_strokes.get(value).cloned().unwrap_or_default()
}

/// The level the top stroke of a value draws at.
fn level(s: &Session, value: &str) -> u8 {
    strokes(s, value).last().and_then(|st| st.level).unwrap()
}

#[test]
fn each_road_type_gets_its_class_and_an_unknown_one_is_named() {
    let mut s = roads("highway", &["residential", "motorway_link", "path", "motorway", "raceway"]);
    let mark = s.notice_mark();
    let out = s.run("layer.styleRoads", &json!({})).unwrap();
    assert_eq!(
        out,
        json!({
            "field": "highway",
            "palette": "classic",
            "classes": [
                {"label": "Motorway", "values": ["motorway", "motorway_link"]},
                {"label": "Local street", "values": ["residential"]},
                {"label": "Path", "values": ["path"]},
            ],
            "other": ["raceway"],
            "otherCount": 1,
        })
    );
    let expected = [("motorway", "Motorway"), ("motorway_link", "Motorway"), ("residential", "Local street"), ("path", "Path")];
    assert_eq!(labels(&s), expected.map(|(v, l)| (v.to_string(), l.to_string())));
    let said = s.notices_since(mark);
    assert!(said.iter().any(|n| n.text.contains("'raceway'")), "{said:?}");
    // Nothing is said when it knows them all.
    let mut known = roads("highway", &["residential", "path"]);
    let mark = known.notice_mark();
    known.run("layer.styleRoads", &json!({})).unwrap();
    assert!(known.notices_since(mark).is_empty(), "{:?}", known.notices_since(mark));
    // The link shares its road's entry in the legend.
    let legend: Vec<String> = layer(&s).renderer.legend().into_iter().map(|e| e.label).collect();
    assert_eq!(legend.iter().filter(|l| *l == "Motorway").count(), 1, "{legend:?}");
}

#[test]
fn a_road_is_drawn_over_a_lesser_one_and_every_casing_under_all_lines() {
    let types =
        ["motorway", "trunk", "primary", "secondary", "tertiary", "residential", "service", "pedestrian", "cycleway", "path", "track"];
    let mut s = roads("highway", &types);
    s.run("layer.styleRoads", &json!({})).unwrap();
    assert!(layer(&s).stroke_levels);
    let levels: Vec<u8> = types.iter().map(|t| level(&s, t)).collect();
    assert!(levels.windows(2).all(|w| w[0] > w[1]), "{levels:?}");
    let Renderer::Unique { other_strokes, .. } = &layer(&s).renderer else { panic!() };
    assert!(levels.iter().all(|l| Some(*l) > other_strokes[0].level));
    for t in types {
        let st = strokes(&s, t);
        let cased = ["motorway", "trunk", "primary", "secondary", "tertiary"].contains(&t);
        assert_eq!(st.len(), if cased { 2 } else { 1 }, "{t}");
        if cased {
            assert_eq!(st[0].level, Some(0), "{t}");
            assert!(other_strokes[0].level > st[0].level, "{t}");
        }
        assert_eq!(st.last().unwrap().dash.is_some(), ["cycleway", "path", "track"].contains(&t), "{t}");
        // The class's own colour and width draw the line, so they can be edited there.
        assert_eq!((st.last().unwrap().color, st.last().unwrap().width), (None, None), "{t}");
    }
}

#[test]
fn the_style_is_offered_where_it_works() {
    let mut s = roads("highway", &["path", "A", "B"]);
    assert!(crate::cmd::roads::has_road_types(layer(&s)));
    // Neither the menu nor the command counts what the definition query leaves out.
    s.run("layer.definitionQuery", &json!({"layer": "roads", "where": "highway <> 'path'"})).unwrap();
    assert!(!crate::cmd::roads::has_road_types(layer(&s)));
    assert!(s.run("layer.styleRoads", &json!({})).is_err());
    // A road type counts wherever it is.
    let mut late = vec!["raceway"; 150];
    late.push("primary");
    assert!(crate::cmd::roads::has_road_types(layer(&roads("highway", &late))));
    let none = roads("highway", &[]);
    assert!(!crate::cmd::roads::has_road_types(layer(&none)));
}

#[test]
fn a_layer_read_in_place_says_what_was_not_looked_at() {
    // Read in place, with the first `read` of its features here.
    let said = |values: &[&str], read: usize| {
        let mut s = roads("class", values);
        let mut ds = layer(&s).dataset.clone();
        let path = std::env::temp_dir().join(format!("rustgis-6288-{}-{read}.shp", std::process::id()));
        rustgis_data::io::write_path(&ds, &path).unwrap();
        let handle = rustgis_data::source::open_path(&path, None).unwrap();
        let id = s.map_mut().add_streamed("streets", rustgis_map::source::SourceLayer::from_path(path.to_str().unwrap(), None, handle));
        for ext in ["shp", "shx", "dbf", "prj", "cpg"] {
            std::fs::remove_file(path.with_extension(ext)).ok();
        }
        if read < values.len() {
            ds = roads("class", &values[..read]).map().layer_by_name("roads").unwrap().dataset.clone();
        }
        s.map_mut().layer_mut(id).unwrap().dataset = ds;
        let mark = s.notice_mark();
        s.run("layer.styleRoads", &json!({"layer": id})).unwrap();
        s.notices_since(mark).iter().map(|n| n.text.clone()).collect::<Vec<_>>()
    };
    let nothing = said(&["A", "B"], 0);
    assert!(
        nothing.len() == 1 && nothing[0].contains("none of its features has been read yet") && nothing[0].contains("'class'"),
        "{nothing:?}"
    );
    let some = said(&["primary", "raceway"], 2);
    assert!(some.len() == 1 && some[0].contains("1 road type(s) it doesn't know among the features read for the view"), "{some:?}");
    assert_eq!(said(&["primary", "path"], 2), [""; 0]);
}

#[test]
fn a_layer_without_road_types_is_refused_and_left_as_it_was() {
    let mut s = roads("kind", &["motorway"]);
    let before = (serde_json::to_string(&s.project).unwrap(), s.undo_depth());
    let e = s.run("layer.styleRoads", &json!({})).unwrap_err();
    assert!(e.contains("highway, class, fclass"), "{e}");
    let e = s.run("layer.styleRoads", &json!({"field": "nowhere"})).unwrap_err();
    assert!(e.contains("no field named 'nowhere'"), "{e}");
    let e = s.run("layer.styleRoads", &json!({"field": "name"})).unwrap_err();
    assert!(e.contains("'name'"), "{e}");
    let e = s.run("layer.styleRoads", &json!({"field": "kind", "palette": "neon"})).unwrap_err();
    assert!(e.contains("classic, quiet, night"), "{e}");
    assert_eq!((serde_json::to_string(&s.project).unwrap(), s.undo_depth()), before);
    // A field of that name with something else in it isn't one of road types.
    let mut s = roads("class", &["A", "B"]);
    assert!(s.run("layer.styleRoads", &json!({})).is_err());
    assert!(!crate::cmd::roads::has_road_types(layer(&s)));
    assert!(crate::cmd::roads::has_road_types(layer(&roads("class", &["A", "primary"]))));
    let mut ds = Dataset::new("areas", GeometryType::Polygon, vec![Field::new("highway", FieldType::Text)]);
    let c = Coord::new;
    ds.push(
        Some(Geometry::Polygon(vec![vec![vec![c(0.0, 0.0), c(1.0, 0.0), c(1.0, 1.0), c(0.0, 0.0)]]])),
        vec![Cell::Text("pedestrian".into())],
    );
    let mut s = Session::new(Project::default());
    s.map_mut().add_dataset(ds);
    let e = s.run("layer.styleRoads", &json!({"layer": "areas"})).unwrap_err();
    assert!(e.contains("line layers"), "{e}");
}

#[test]
fn a_field_named_by_hand_works_like_highway() {
    let values = ["motorway", "residential", "track"];
    let (mut osm, mut own) = (roads("highway", &values), roads("kind", &values));
    osm.run("layer.styleRoads", &json!({})).unwrap();
    assert_eq!(own.run("layer.styleRoads", &json!({"field": "KIND"})).unwrap()["field"], "kind");
    assert_eq!(labels(&own), labels(&osm));
    assert!(values.iter().all(|v| strokes(&own, v) == strokes(&osm, v)));
    // Overture Maps' field and Geofabrik's are found too, and other spellings are read.
    for field in ["class", "fclass"] {
        let mut s = roads(field, &["Living Street", "primary"]);
        let out = s.run("layer.styleRoads", &json!({})).unwrap();
        assert_eq!(out["classes"][1], json!({"label": "Local street", "values": ["Living Street"]}), "{out}");
    }
}

#[test]
fn the_palettes_change_only_the_colours() {
    let values = ["motorway", "residential"];
    let drawn = |palette: &str| {
        let mut s = roads("highway", &values);
        assert_eq!(s.run("layer.styleRoads", &json!({"palette": palette})).unwrap()["palette"], palette);
        let Renderer::Unique { classes, .. } = layer(&s).renderer.clone() else { panic!() };
        (classes.iter().map(|c| c.1.stroke).collect::<Vec<_>>(), classes.iter().map(|c| c.1.stroke_width).collect::<Vec<_>>())
    };
    let (classic, quiet, night) = (drawn("classic"), drawn("quiet"), drawn("night"));
    assert!(classic.0 != quiet.0 && quiet.0 != night.0 && classic.0 != night.0);
    assert!(classic.1 == quiet.1 && quiet.1 == night.1);
    assert!(quiet.0.iter().all(|c| c.r().abs_diff(c.b()) < 12), "{:?}", quiet.0);
}

#[test]
fn styling_is_one_undo_step_and_is_saved_with_the_project() {
    let mut s = roads("highway", &["motorway", "residential", "raceway"]);
    let (before, depth) = (layer(&s).renderer.clone(), s.undo_depth());
    s.run("layer.styleRoads", &json!({"palette": "night"})).unwrap();
    assert_eq!(s.undo_depth(), depth + 1);
    let styled = (layer(&s).renderer.clone(), layer(&s).stroke_levels);
    let saved: Project = serde_json::from_str(&serde_json::to_string(&s.project).unwrap()).unwrap();
    let opened = saved.map().layer_by_name("roads").unwrap();
    assert_eq!((opened.renderer.clone(), opened.stroke_levels), styled);
    s.run("edit.undo", &Value::Null).unwrap();
    assert_eq!((layer(&s).renderer.clone(), layer(&s).stroke_levels), (before, false));
}
