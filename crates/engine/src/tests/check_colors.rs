//! `map.checkColors`: the map's colours that are hard to tell apart (#6286).

use super::*;
use rustgis_data::{Dataset, Field, FieldType, Geometry, GeometryType, Value as Cell};
use rustgis_geom::Coord;
use rustgis_map::Renderer;
use rustgis_map::color::{Ramp, Rgba};
use rustgis_map::symbology::Symbol;

/// As light as each other, and one colour to someone who sees no green.
const RED: Rgba = Rgba::rgb(214, 96, 77);
const GREEN: Rgba = Rgba::rgb(120, 150, 60);
const BLUE: Rgba = Rgba::rgb(20, 40, 120);
const WHITE: Rgba = Rgba::rgb(255, 255, 255);

fn square(x: f64, y: f64, side: f64) -> Geometry {
    let c = Coord::new;
    Geometry::Polygon(vec![vec![vec![c(x, y), c(x + side, y), c(x + side, y + side), c(x, y + side), c(x, y)]]])
}

/// A layer drawn by its field `use`, each value in the colour given for it, without outlines.
fn classed(s: &mut Session, name: &str, kind: GeometryType, colors: &[(&str, Rgba)], features: Vec<(&str, Geometry)>) -> u32 {
    let mut ds = Dataset::new(name, kind, vec![Field::new("use", FieldType::Text)]);
    for (value, g) in features {
        ds.push(Some(g), vec![Cell::Text(value.into())]);
    }
    let base = Symbol { stroke_width: if kind == GeometryType::Polyline { 1.5 } else { 0.0 }, ..Symbol::default_for(kind, 0) };
    let mut renderer = Renderer::unique(&ds, &[], "use", Ramp::Viridis, base).unwrap();
    if let Renderer::Unique { classes, .. } = &mut renderer {
        for (value, symbol) in classes {
            let color = colors.iter().find(|c| c.0 == value).unwrap().1;
            (symbol.fill, symbol.stroke) = (color, color);
        }
    }
    let id = s.map_mut().add_dataset(ds);
    s.map_mut().layer_mut(id).unwrap().renderer = renderer;
    id
}

/// A map on white paper.
fn paper() -> Session {
    let mut s = Session::new(Project::default());
    s.run("map.basemap", &json!({"name": "blank"})).unwrap();
    s
}

fn check(s: &mut Session, p: Value) -> Value {
    s.run("map.checkColors", &p).unwrap()
}

/// The problems of one check, as (class, the other's class).
fn pairs(found: &Value, check: &str) -> Vec<(String, String)> {
    let text = |v: &Value| v.as_str().unwrap_or("-").to_string();
    let rows = found["problems"].as_array().unwrap().iter().filter(|p| p["check"] == check);
    rows.map(|p| (text(&p["class"]), text(&p["other"]["class"]))).collect()
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.into(), b.into())
}

#[test]
fn a_red_and_a_green_of_one_lightness_are_listed_for_deuteranopia_only() {
    let mut s = paper();
    let land = [("farm", RED), ("forest", GREEN), ("water", BLUE)];
    let shapes = vec![("farm", square(0.0, 0.0, 1.0)), ("forest", square(1.0, 0.0, 1.0)), ("water", square(2.0, 0.0, 1.0))];
    classed(&mut s, "land", GeometryType::Polygon, &land, shapes);
    let found = check(&mut s, json!({}));
    assert_eq!(pairs(&found, "alike"), [pair("farm", "forest")], "{found}");
    let row = &found["problems"][0];
    assert_eq!((&row["vision"], &row["needed"], &row["touching"]), (&json!("deuteranopia"), &json!(8.0), &json!(true)));
    assert_eq!((&row["color"], &row["other"]["color"]), (&json!("#D6604D"), &json!("#78963C")));
    assert!(row["value"].as_f64().unwrap() < 2.0, "{row}");
    assert_eq!(row["value"], row["byVision"]["deuteranopia"]);
    assert!(row["byVision"]["normal"].as_f64().unwrap() > 20.0, "{row}");
    assert_eq!(row["byVision"].as_object().unwrap().len(), 4);
    // Everyone else tells them apart.
    for vision in [json!("normal"), json!(["normal", "tritanopia"])] {
        assert_eq!(pairs(&check(&mut s, json!({"vision": vision})), "alike"), [], "{vision}");
    }
    // They are as light as each other, so not in black and white.
    assert_eq!(pairs(&check(&mut s, json!({"vision": "achromatopsia"})), "alike"), [pair("farm", "forest")]);
}

#[test]
fn classes_that_touch_come_first() {
    let mut s = paper();
    // The pair apart is the more alike of the two.
    let near = Rgba::rgb(24, 46, 130);
    let land = [("a", BLUE), ("b", BLUE), ("c", RED), ("d", GREEN), ("e", near)];
    let shapes = vec![
        ("a", square(0.0, 0.0, 1.0)),
        ("b", square(5.0, 0.0, 1.0)),
        ("c", square(10.0, 0.0, 1.0)),
        // Its corners aren't on c's, but its edge is.
        ("d", square(11.0, 0.25, 0.5)),
        ("e", square(20.0, 0.0, 1.0)),
    ];
    classed(&mut s, "land", GeometryType::Polygon, &land, shapes);
    let found = check(&mut s, json!({}));
    let listed = pairs(&found, "alike");
    assert_eq!(listed[..2], [pair("c", "d"), pair("a", "b")], "{found}");
    assert_eq!(listed.len(), 4);
    let touching: Vec<&Value> = found["problems"].as_array().unwrap().iter().map(|p| &p["touching"]).collect();
    assert_eq!(touching[..2], [&json!(true), &json!(false)]);
    // At most as many as asked for, and it says there are more.
    let one = check(&mut s, json!({"limit": 1}));
    assert_eq!((one["problems"].as_array().unwrap().len(), &one["problemCount"], &one["truncated"]), (1, &json!(4), &json!(true)));
}

#[test]
fn areas_that_cross_touch() {
    let mut s = paper();
    let area = |w: f64, h: f64| {
        let c = |x: f64, y: f64| Coord::new(x * w, y * h);
        Geometry::Polygon(vec![vec![vec![c(-1.0, -1.0), c(1.0, -1.0), c(1.0, 1.0), c(-1.0, 1.0), c(-1.0, -1.0)]]])
    };
    // A cross: no corner of one is in the other, or on its edges.
    classed(&mut s, "land", GeometryType::Polygon, &[("a", BLUE), ("b", BLUE)], vec![("a", area(5.0, 1.0)), ("b", area(1.0, 5.0))]);
    let found = check(&mut s, json!({}));
    assert_eq!(pairs(&found, "alike"), [pair("a", "b")], "{found}");
    assert_eq!(found["problems"][0]["touching"], true, "{found}");
}

#[test]
fn what_differs_in_more_than_colour_is_told_apart() {
    let mut s = paper();
    let line = |y: f64| Geometry::Line(vec![vec![Coord::new(0.0, y), Coord::new(1.0, y)]]);
    let roads = classed(&mut s, "roads", GeometryType::Polyline, &[("a", RED), ("b", GREEN)], vec![("a", line(0.0)), ("b", line(1.0))]);
    let point = |x: f64| Geometry::Point(Coord::new(x, 5.0));
    let sites = classed(&mut s, "sites", GeometryType::Point, &[("a", RED), ("b", GREEN)], vec![("a", point(0.0)), ("b", point(1.0))]);
    assert_eq!(pairs(&check(&mut s, json!({})), "alike").len(), 2);
    let set = |s: &mut Session, id: u32, change: fn(&mut Symbol)| {
        if let Renderer::Unique { classes, .. } = &mut s.map_mut().layer_mut(id).unwrap().renderer {
            change(&mut classes[1].1);
        }
    };
    set(&mut s, roads, |b| b.stroke_width = 3.0);
    set(&mut s, sites, |b| b.marker = rustgis_map::symbology::Marker::Square);
    assert_eq!(pairs(&check(&mut s, json!({})), "alike"), []);
}

#[test]
fn a_line_without_a_width_is_not_told_apart_by_it() {
    let mut s = paper();
    let line = |y: f64| Geometry::Line(vec![vec![Coord::new(0.0, y), Coord::new(1.0, y)]]);
    let roads = classed(&mut s, "roads", GeometryType::Polyline, &[("a", RED), ("b", GREEN)], vec![("a", line(0.0)), ("b", line(1.0))]);
    let set = |s: &mut Session, width: f32| {
        if let Renderer::Unique { class_strokes, .. } = &mut s.map_mut().layer_mut(roads).unwrap().renderer {
            class_strokes.insert("b".into(), vec![rustgis_map::symbology::LineStroke { width: Some(width), ..Default::default() }]);
        }
    };
    set(&mut s, 0.0);
    assert_eq!(pairs(&check(&mut s, json!({})), "alike"), [pair("a", "b")]);
    set(&mut s, 3.0);
    assert_eq!(pairs(&check(&mut s, json!({})), "alike"), []);
}

#[test]
fn only_what_covers_an_area_hides_what_is_under_it() {
    let mut s = paper();
    let line = Geometry::Line(vec![vec![Coord::new(0.0, 0.0), Coord::new(1.0, 1.0)]]);
    let rails = classed(&mut s, "rails", GeometryType::Polyline, &[("rail", RED)], vec![("rail", line)]);
    s.map_mut().layer_mut(rails).unwrap().symbol_by.stroke = Some("'#ff0000'".into());
    let mask = classed(&mut s, "mask", GeometryType::Polygon, &[("m", RED)], vec![("m", square(5.0, 5.0, 1.0))]);
    classed(&mut s, "sites", GeometryType::Point, &[("x", WHITE)], vec![("x", Geometry::Point(Coord::new(0.5, 0.5)))]);
    // The place is in the extent of the lines, whose colour isn't known, but on the basemap.
    let found = check(&mut s, json!({"layers": "sites"}));
    assert_eq!((pairs(&found, "contrast"), &found["notChecked"]), (vec![pair("x", "-")], &json!([])), "{found}");
    // An inverted layer fills all but its polygons.
    s.map_mut().layer_mut(mask).unwrap().inverted = true;
    let found = check(&mut s, json!({"layers": "sites"}));
    assert_eq!(pairs(&found, "contrast"), [], "{found}");
    assert!(found["notChecked"][0]["reason"].as_str().unwrap().starts_with("1 of the 1 features looked up"), "{found}");
}

#[test]
fn a_line_is_compared_with_the_areas_it_crosses() {
    let mut s = paper();
    let line = |y: f64| Geometry::Line(vec![vec![Coord::new(0.1, y), Coord::new(0.5, y), Coord::new(0.9, y)]]);
    let (light, dark) = (Rgba::rgb(210, 210, 210), Rgba::rgb(60, 60, 60));
    classed(
        &mut s,
        "areas",
        GeometryType::Polygon,
        &[("park", WHITE), ("lake", BLUE)],
        vec![("park", square(0.0, 0.0, 1.0)), ("lake", square(0.0, 1.0, 1.0))],
    );
    // New layers go on top.
    classed(
        &mut s,
        "paths",
        GeometryType::Polyline,
        &[("light", light), ("dark", dark)],
        vec![("light", line(0.3)), ("light", line(1.3)), ("dark", line(0.6))],
    );
    let found = check(&mut s, json!({"layers": "paths"}));
    // The light one is fine over the lake, and the dark one over the park.
    assert_eq!(pairs(&found, "contrast"), [pair("light", "park")], "{found}");
    let row = &found["problems"][0];
    assert_eq!((&row["value"], &row["needed"], &row["features"]), (&json!(1.5), &json!(3.0), &json!(1)));
    assert_eq!((&row["other"]["layer"], &row["other"]["color"]), (&json!("areas"), &json!("#FFFFFF")));
    // A wider dark line under it makes it stand out.
    let strokes = json!([{"color": "#202020", "width": 4}, {"color": "#D2D2D2", "width": 2}]);
    s.run("layer.lineStrokes", &json!({"layer": "paths", "value": "light", "strokes": strokes})).unwrap();
    assert_eq!(pairs(&check(&mut s, json!({"layers": "paths"})), "contrast"), []);
}

#[test]
fn a_pale_area_needs_an_outline() {
    let mut s = paper();
    let pale = Rgba::rgb(235, 235, 225);
    let id = classed(&mut s, "plots", GeometryType::Polygon, &[("plot", pale)], vec![("plot", square(0.0, 0.0, 1.0))]);
    let found = check(&mut s, json!({}));
    assert_eq!(pairs(&found, "area"), [pair("plot", "-")], "{found}");
    // The basemap is what is under it.
    assert_eq!((&found["problems"][0]["other"]["layer"], &found["problems"][0]["other"]["color"]), (&json!(null), &json!("#FFFFFF")));
    let outline = |s: &mut Session, color: Rgba| {
        if let Renderer::Unique { classes, .. } = &mut s.map_mut().layer_mut(id).unwrap().renderer {
            (classes[0].1.stroke, classes[0].1.stroke_width) = (color, 1.0);
        }
    };
    outline(&mut s, Rgba::rgb(200, 200, 200));
    assert_eq!(pairs(&check(&mut s, json!({})), "area").len(), 1, "a pale outline is no help");
    outline(&mut s, Rgba::rgb(40, 40, 40));
    assert_eq!(pairs(&check(&mut s, json!({})), "area"), []);
}

#[test]
fn colours_are_judged_as_see_through_as_they_are_drawn() {
    let mut s = paper();
    let dark = Rgba::rgb(40, 40, 40);
    classed(&mut s, "plots", GeometryType::Polygon, &[("plot", dark)], vec![("plot", square(0.0, 0.0, 1.0))]);
    assert_eq!(pairs(&check(&mut s, json!({})), "area"), []);
    s.run("layer.transparency", &json!({"layer": "plots", "value": 80})).unwrap();
    let found = check(&mut s, json!({}));
    assert_eq!(pairs(&found, "area"), [pair("plot", "-")]);
    // A fifth of the way from white to it.
    assert_eq!(found["problems"][0]["color"], "#D4D4D4");
}

#[test]
fn a_see_through_layer_over_areas_is_said_to_be_compared_roughly() {
    let mut s = paper();
    let shapes = || vec![("a", square(0.0, 0.0, 1.0)), ("b", square(1.0, 0.0, 1.0))];
    let mut reasons = |name: &str| {
        classed(&mut s, name, GeometryType::Polygon, &[("a", RED), ("b", GREEN)], shapes());
        s.run("layer.transparency", &json!({"layer": name, "value": 50})).unwrap();
        let found = check(&mut s, json!({"layers": name}));
        assert_eq!(pairs(&found, "alike"), [pair("a", "b")], "{found}");
        found["notChecked"].as_array().unwrap().iter().map(|n| n["reason"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(reasons("on paper"), [""; 0]);
    let said = reasons("on areas");
    assert!(said.len() == 1 && said[0].starts_with("it is see-through: its classes were compared"), "{said:?}");
}

#[test]
fn a_place_is_not_compared_with_the_basemap_where_an_area_may_not_have_been_read() {
    let mut s = paper();
    let mut parks = Dataset::new("parks", GeometryType::Polygon, vec![Field::new("n", FieldType::Integer)]);
    for (n, x) in [(0, 0.0), (1, 4.0)] {
        parks.push(Some(square(x, 0.0, 1.0)), vec![Cell::Int(n)]);
    }
    let path = std::env::temp_dir().join(format!("rustgis-6286-{}.shp", std::process::id()));
    rustgis_data::io::write_path(&parks, &path).unwrap();
    let handle = rustgis_data::source::open_path(&path, None).unwrap();
    s.map_mut().add_streamed("parks", rustgis_map::source::SourceLayer::from_path(path.to_str().unwrap(), None, handle));
    for ext in ["shp", "shx", "dbf", "prj", "cpg"] {
        std::fs::remove_file(path.with_extension(ext)).ok();
    }
    let line = |x: f64| Geometry::Line(vec![vec![Coord::new(x, 0.5), Coord::new(x + 0.2, 0.5), Coord::new(x + 0.4, 0.5)]]);
    // One lies in the park that was not read, the other outside all of them.
    classed(&mut s, "paths", GeometryType::Polyline, &[("in", WHITE), ("out", WHITE)], vec![("in", line(4.2)), ("out", line(9.0))]);
    let found = check(&mut s, json!({"layers": "paths"}));
    assert_eq!(pairs(&found, "contrast"), [pair("out", "-")], "{found}");
    let reason = found["notChecked"][0]["reason"].as_str().unwrap();
    assert!(reason.starts_with("1 of the 2 features looked up"), "{found}");
    let parks = check(&mut s, json!({"layers": "parks"}));
    assert_eq!(parks["notChecked"][0]["checks"], json!(["area"]), "{parks}");
}

#[test]
fn what_cannot_be_judged_is_named() {
    let mut s = paper();
    let shapes = vec![("a", square(0.0, 0.0, 1.0)), ("b", square(1.0, 0.0, 1.0))];
    let plots = classed(&mut s, "plots", GeometryType::Polygon, &[("a", RED), ("b", GREEN)], shapes);
    let dot = vec![("x", Geometry::Point(Coord::new(0.5, 0.5)))];
    let sites = classed(&mut s, "sites", GeometryType::Point, &[("x", WHITE)], dot);
    assert_eq!(pairs(&check(&mut s, json!({})), "contrast").len(), 0, "white stands out on red");
    s.map_mut().layer_mut(plots).unwrap().symbol_by.fill = Some("'#ff0000'".into());
    let found = check(&mut s, json!({}));
    assert_eq!(found["problems"], json!([]), "{found}");
    let reasons: Vec<(&str, &str)> =
        found["notChecked"].as_array().unwrap().iter().map(|n| (n["layer"].as_str().unwrap(), n["reason"].as_str().unwrap())).collect();
    assert_eq!(
        reasons,
        [
            ("plots", "it is coloured by an expression"),
            (
                "sites",
                "1 of the 1 features looked up lie on an image, tiles, or a layer that is read in place or whose colours are not known"
            ),
        ]
    );
    // One asked for that isn't drawn is named too, not passed in silence.
    s.map_mut().layer_mut(sites).unwrap().visible = false;
    assert_eq!(check(&mut s, json!({"layers": ["sites"]}))["notChecked"][0]["layer"], "sites");
}

#[test]
fn how_many_features_were_looked_up_is_said() {
    let mut s = paper();
    let line = |i: usize| Geometry::Line(vec![vec![Coord::new(0.0, i as f64 / 100.0), Coord::new(1.0, i as f64 / 100.0)]]);
    classed(&mut s, "paths", GeometryType::Polyline, &[("path", WHITE)], (0..1_000).map(|i| ("path", line(i))).collect());
    let found = check(&mut s, json!({}));
    let row = &found["problems"][0];
    assert_eq!((&row["features"], &row["lookedUp"], &row["classFeatures"]), (&json!(200), &json!(200), &json!(1_000)), "{found}");
    // One without a place has nothing under it to look up.
    let nowhere = Geometry::Line(vec![vec![Coord::new(f64::NAN, 0.0), Coord::new(f64::NAN, 1.0)]]);
    classed(&mut s, "nowhere", GeometryType::Polyline, &[("path", WHITE)], vec![("path", nowhere)]);
    let found = check(&mut s, json!({"layers": "nowhere"}));
    assert_eq!(found["problemCount"], 0, "{found}");
    assert_eq!(found["notChecked"][0]["reason"], "none of its features looked up has a place on the globe", "{found}");
}

#[test]
fn graduated_colours_are_not_compared_with_each_other() {
    let mut s = world();
    s.run("layer.symbology", &json!({"layer": "Countries", "type": "graduated", "field": "pop_est", "classes": 9})).unwrap();
    assert_eq!(pairs(&check(&mut s, json!({"layers": "Countries"})), "alike"), []);
}

#[test]
fn a_check_changes_nothing() {
    let mut s = world();
    let before = (serde_json::to_string(&s.project).unwrap(), s.dirty(), s.undo_depth());
    let mark = s.notice_mark();
    check(&mut s, json!({}));
    assert_eq!((serde_json::to_string(&s.project).unwrap(), s.dirty(), s.undo_depth()), before);
    assert!(s.notices_since(mark).is_empty(), "{:?}", s.notices_since(mark));
}

#[test]
fn wrong_parameters_are_refused() {
    let mut s = paper();
    for (p, why) in [
        (json!({"vision": "tetrachromacy"}), "unknown colour vision"),
        (json!({"vision": []}), "at least one"),
        (json!({"vision": 3}), "colour vision's code"),
        (json!({"limit": 0}), "limit"),
        (json!({"layers": "nowhere"}), "no layer named"),
    ] {
        let e = s.run("map.checkColors", &p).unwrap_err();
        assert!(e.contains(why), "{p}: {e}");
    }
}
