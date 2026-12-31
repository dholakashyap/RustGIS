//! `map.checkColors`: the classes of a layer that are hard to tell apart (#6286).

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

fn square(x: f64, y: f64, side: f64) -> Geometry {
    let c = Coord::new;
    Geometry::Polygon(vec![vec![vec![c(x, y), c(x + side, y), c(x + side, y + side), c(x, y + side), c(x, y)]]])
}

/// A layer, made the active one, drawn by its field `use`: each value in the colour given for it,
/// without outlines.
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
    s.active_layer = Some(id);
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

/// The problems, as (class, the other's class).
fn pairs(found: &Value) -> Vec<(String, String)> {
    let text = |v: &Value| v.as_str().unwrap_or("-").to_string();
    found["problems"].as_array().unwrap().iter().map(|p| (text(&p["class"]), text(&p["other"]["class"]))).collect()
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
    assert_eq!(pairs(&found), [pair("farm", "forest")], "{found}");
    let row = &found["problems"][0];
    assert_eq!((&row["vision"], &row["needed"], &row["touching"]), (&json!("deuteranopia"), &json!(8.0), &json!(true)));
    assert_eq!((&row["color"], &row["other"]["color"]), (&json!("#D6604D"), &json!("#78963C")));
    assert!(row["value"].as_f64().unwrap() < 2.0, "{row}");
    assert_eq!(row["value"], row["byVision"]["deuteranopia"]);
    assert!(row["byVision"]["normal"].as_f64().unwrap() > 20.0, "{row}");
    assert_eq!(row["byVision"].as_object().unwrap().len(), 4);
    // Everyone else tells them apart.
    for vision in [json!("normal"), json!(["normal", "tritanopia"])] {
        assert_eq!(pairs(&check(&mut s, json!({"vision": vision}))), [], "{vision}");
    }
    // They are as light as each other, so not in black and white.
    assert_eq!(pairs(&check(&mut s, json!({"vision": "achromatopsia"}))), [pair("farm", "forest")]);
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
    let listed = pairs(&found);
    assert_eq!(listed[..2], [pair("c", "d"), pair("a", "b")], "{found}");
    assert_eq!(listed.len(), 4);
    let touching: Vec<&Value> = found["problems"].as_array().unwrap().iter().map(|p| &p["touching"]).collect();
    assert_eq!(touching[..2], [&json!(true), &json!(false)]);
    // With a small limit the count is still of all, and those listed are the first ones.
    for limit in 1..=3 {
        let some = check(&mut s, json!({"limit": limit}));
        assert_eq!((pairs(&some), &some["problemCount"], &some["truncated"]), (listed[..limit].to_vec(), &json!(4), &json!(true)));
    }
    assert_eq!(check(&mut s, json!({"limit": 4}))["truncated"], false);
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
    assert_eq!(pairs(&found), [pair("a", "b")], "{found}");
    assert_eq!(found["problems"][0]["touching"], true, "{found}");
}

#[test]
fn many_classes_are_all_counted_and_the_first_ones_listed() {
    let mut s = paper();
    // Every one of 60 classes looks like every other. Two of them touch, and they are neither the
    // first nor the most alike.
    let names: Vec<String> = (0..60).map(|i| format!("{i:02}")).collect();
    let colors: Vec<(&str, Rgba)> = names.iter().zip(0..).map(|(n, i): (_, u8)| (n.as_str(), Rgba::rgb(20 + i / 8, 40, 120))).collect();
    let at = |i: usize| if i == 59 { 31.0 } else { i as f64 * 3.0 };
    let shapes = names.iter().enumerate().map(|(i, n)| (n.as_str(), square(at(i), 0.0, 1.0))).collect();
    classed(&mut s, "land", GeometryType::Polygon, &colors, shapes);
    let all = check(&mut s, json!({"limit": 2000}));
    assert_eq!((&all["problemCount"], pairs(&all).len()), (&json!(60 * 59 / 2), 60 * 59 / 2));
    assert_eq!(pairs(&all)[0], pair("10", "59"), "10 is at 30 to 31");
    let few = check(&mut s, json!({"limit": 3}));
    assert_eq!((pairs(&few), &few["problemCount"]), (pairs(&all)[..3].to_vec(), &all["problemCount"]));
    let values: Vec<f64> = all["problems"].as_array().unwrap()[1..].iter().map(|p| p["value"].as_f64().unwrap()).collect();
    assert!(values.windows(2).all(|w| w[0] <= w[1]));
}

#[test]
fn an_area_in_another_touches_it_and_one_in_its_hole_does_not() {
    let mut s = paper();
    let ring = |g: Geometry| if let Geometry::Polygon(mut p) = g { p.remove(0).remove(0) } else { panic!() };
    let holed = Geometry::Polygon(vec![vec![ring(square(0.0, 0.0, 10.0)), ring(square(2.0, 2.0, 6.0))]]);
    let shapes = vec![("a", holed), ("b", square(4.0, 4.0, 1.0)), ("c", square(0.5, 0.5, 1.0))];
    classed(&mut s, "land", GeometryType::Polygon, &[("a", BLUE), ("b", BLUE), ("c", BLUE)], shapes);
    let found = check(&mut s, json!({}));
    let touching: Vec<_> = found["problems"].as_array().unwrap().iter().map(|p| p["touching"] == true).collect();
    assert_eq!((pairs(&found), touching), (vec![pair("a", "c"), pair("a", "b"), pair("b", "c")], vec![true, false, false]));
}

#[test]
fn classes_with_the_same_hatch_are_compared_by_its_colours() {
    use rustgis_map::fills::{FillLayer, FillPattern};
    let mut s = paper();
    let shapes = vec![("a", square(0.0, 0.0, 1.0)), ("b", square(1.0, 0.0, 1.0))];
    let id = classed(&mut s, "land", GeometryType::Polygon, &[("a", RED), ("b", GREEN)], shapes);
    let hatch = |angle: f32, color: Option<Rgba>| FillLayer {
        color,
        pattern: FillPattern::Hatch { angle, spacing: 6.0, width: 1.0, offset: 0.0 },
        level: None,
    };
    let mut found = |a: FillLayer, b: FillLayer| {
        if let Renderer::Unique { class_fills, .. } = &mut s.map_mut().layer_mut(id).unwrap().renderer {
            *class_fills = [("a".to_string(), vec![a]), ("b".to_string(), vec![b])].into();
        }
        check(&mut s, json!({}))
    };
    let same = found(hatch(45.0, None), hatch(45.0, None));
    assert_eq!((pairs(&same), &same["problems"][0]["color"]), (vec![pair("a", "b")], &json!("#D6604D")), "{same}");
    // 178 degrees is 4 from 2.
    assert_eq!(pairs(&found(hatch(2.0, None), hatch(178.0, None))).len(), 1);
    assert_eq!(pairs(&found(hatch(45.0, Some(RED)), hatch(45.0, Some(BLUE)))), [], "another colour");
    assert_eq!(pairs(&found(hatch(45.0, None), hatch(135.0, None))), [], "another direction");
    assert_eq!(pairs(&found(hatch(45.0, None), FillLayer::default())), [], "a hatch and a plain fill");
    // Black under half white is grey, and grey under an opaque fill isn't seen.
    let plain = |color: Rgba| FillLayer { color: Some(color), ..Default::default() };
    let mut stacks = |a: &[FillLayer], b: &[FillLayer]| {
        if let Renderer::Unique { class_fills, .. } = &mut s.map_mut().layer_mut(id).unwrap().renderer {
            *class_fills = [("a".to_string(), a.to_vec()), ("b".to_string(), b.to_vec())].into();
        }
        check(&mut s, json!({}))
    };
    let grey = stacks(&[plain(Rgba::rgb(0, 0, 0)), plain(Rgba::rgb(255, 255, 255).with_alpha(128))], &[plain(Rgba::rgb(128, 128, 128))]);
    assert_eq!(
        (pairs(&grey), &grey["problems"][0]["color"], &grey["notChecked"]),
        (vec![pair("a", "b")], &json!("#808080"), &json!([])),
        "{grey}"
    );
    assert_eq!(pairs(&stacks(&[hatch(45.0, None), plain(BLUE)], &[plain(BLUE)])).len(), 1);
    assert_eq!(pairs(&stacks(&[hatch(45.0, Some(RED)), plain(BLUE.with_alpha(60))], &[plain(BLUE.with_alpha(60))])), []);
}

#[test]
fn what_differs_in_more_than_colour_is_told_apart() {
    use rustgis_map::symbology::{Dash, LineStroke, Marker};
    let mut s = paper();
    let line = |y: f64| Geometry::Line(vec![vec![Coord::new(0.0, y), Coord::new(1.0, y)]]);
    let roads = classed(&mut s, "roads", GeometryType::Polyline, &[("a", RED), ("b", GREEN)], vec![("a", line(0.0)), ("b", line(1.0))]);
    let mut strokes = |a: &[LineStroke], b: &[LineStroke]| {
        if let Renderer::Unique { class_strokes, .. } = &mut s.map_mut().layer_mut(roads).unwrap().renderer {
            *class_strokes = [("a".to_string(), a.to_vec()), ("b".to_string(), b.to_vec())].into();
        }
        pairs(&check(&mut s, json!({"layer": "roads"}))).len()
    };
    let wide = |width: f32| LineStroke { width: Some(width), ..Default::default() };
    assert_eq!(strokes(&[wide(1.5)], &[wide(2.0)]), 1);
    assert_eq!(strokes(&[wide(1.5)], &[wide(3.0)]), 0);
    // One without a width isn't told apart by it.
    assert_eq!(strokes(&[wide(1.5)], &[wide(0.0)]), 1);
    assert_eq!(strokes(&[wide(1.5)], &[LineStroke { dash: Dash::new(&[4.0, 2.0]), ..wide(1.5) }]), 0);
    let casing = |color: Rgba| LineStroke { color: Some(color), ..wide(3.0) };
    assert_eq!(strokes(&[casing(BLUE), wide(1.5)], &[casing(BLUE), wide(1.5)]), 1);
    assert_eq!(strokes(&[casing(BLUE), wide(1.5)], &[casing(RED), wide(1.5)]), 0);
    // A stroke under a wider one, or one as wide, isn't seen; under a see-through one it is.
    let under = |color: Rgba| LineStroke { color: Some(color), ..wide(1.0) };
    assert_eq!(strokes(&[under(BLUE), wide(3.0)], &[under(RED), wide(3.0)]), 1);
    let clear = LineStroke { color: Some(RED.with_alpha(60)), ..wide(1.5) };
    assert_eq!(strokes(&[casing(BLUE), clear], &[casing(Rgba::rgb(255, 255, 255)), clear]), 0);
    let point = |x: f64| Geometry::Point(Coord::new(x, 5.0));
    let sites = classed(&mut s, "sites", GeometryType::Point, &[("a", RED), ("b", GREEN)], vec![("a", point(0.0)), ("b", point(1.0))]);
    assert_eq!(pairs(&check(&mut s, json!({}))), [pair("a", "b")]);
    if let Renderer::Unique { classes, .. } = &mut s.map_mut().layer_mut(sites).unwrap().renderer {
        classes[1].1.marker = Marker::Square;
    }
    assert_eq!(pairs(&check(&mut s, json!({}))), []);
}

#[test]
fn a_style_that_cannot_be_judged_is_named() {
    use rustgis_map::fills::{FillLayer, FillPattern};
    let mut s = paper();
    let shapes = || vec![("a", square(0.0, 0.0, 1.0)), ("b", square(1.0, 0.0, 1.0)), ("c", square(2.0, 0.0, 1.0))];
    let colors = [("a", BLUE), ("b", BLUE), ("c", BLUE)];
    let id = classed(&mut s, "land", GeometryType::Polygon, &colors, shapes());
    let said = |found: &Value| -> Vec<(Value, String)> {
        let rows = found["notChecked"].as_array().unwrap().iter();
        rows.map(|n| (n["class"].clone(), n["reason"].as_str().unwrap().to_string())).collect()
    };
    let plain = s.map().layer(id).unwrap().clone();
    assert_eq!(said(&check(&mut s, json!({}))), []);
    // One class with a gradient: the others are still compared.
    let gradient: FillPattern = serde_json::from_value(json!({"kind": "gradient"})).unwrap();
    if let Renderer::Unique { class_fills, .. } = &mut s.map_mut().layer_mut(id).unwrap().renderer {
        class_fills.insert("b".into(), vec![FillLayer { pattern: gradient, ..Default::default() }]);
    }
    let found = check(&mut s, json!({}));
    assert_eq!(pairs(&found), [pair("a", "c")]);
    assert_eq!(said(&found), [(json!("b"), "its fill changes colour from one place to another".to_string())]);
    let changes: [(fn(&mut rustgis_map::Layer), &str); 5] = [
        (|l| l.symbol_by.fill = Some("'#ff0000'".into()), "it is coloured by an expression"),
        (|l| l.blend = rustgis_map::effects::Blend::Multiply, "it is blended with what is under it"),
        (|l| l.inverted = true, "it fills the outside of its polygons"),
        (|l| l.visible = false, "it is not drawn at the map's scale"),
        (|l| l.renderer = Renderer::Single(rustgis_map::Symbol::default_for(GeometryType::Polygon, 1)), "it is not drawn by Unique Values"),
    ];
    for (change, why) in changes {
        let l = s.map_mut().layer_mut(id).unwrap();
        *l = plain.clone();
        change(l);
        let found = check(&mut s, json!({}));
        assert_eq!((said(&found), pairs(&found)), (vec![(Value::Null, why.to_string())], vec![]), "{found}");
    }
    // See-through, it looks as on white only where nothing is under it.
    *s.map_mut().layer_mut(id).unwrap() = plain;
    s.run("layer.transparency", &json!({"layer": id, "value": 50})).unwrap();
    let found = check(&mut s, json!({}));
    assert_eq!((said(&found), &found["problems"][0]["color"]), (vec![], &json!("#8993BB")), "{found}");
    classed(&mut s, "over", GeometryType::Polygon, &colors, shapes());
    s.run("layer.transparency", &json!({"layer": "over", "value": 50})).unwrap();
    let found = check(&mut s, json!({}));
    assert!(said(&found).len() == 1 && said(&found)[0].1.starts_with("it is see-through"), "{found}");
    assert_eq!(pairs(&found).len(), 3);
}

#[test]
fn a_class_that_is_switched_off_is_not_compared() {
    let mut s = paper();
    let shapes = vec![("a", square(0.0, 0.0, 1.0)), ("b", square(1.0, 0.0, 1.0)), ("c", square(2.0, 0.0, 1.0))];
    let id = classed(&mut s, "land", GeometryType::Polygon, &[("a", BLUE), ("b", BLUE), ("c", BLUE)], shapes);
    if let Renderer::Unique { off, .. } = &mut s.map_mut().layer_mut(id).unwrap().renderer {
        off.insert("b".into());
    }
    assert_eq!(pairs(&check(&mut s, json!({}))), [pair("a", "c")]);
}

/// `n` wide strips of two classes on top of each other, with a wave of `corners` corners each. No
/// strip reaches one of the other class.
fn strips(s: &mut Session, n: usize, corners: usize) {
    let strip = |i: usize| {
        let y = i as f64 + if i % 2 == 0 { 0.0 } else { n as f64 * 2.0 };
        let wave = |k: usize, up: f64| Coord::new(k as f64 * 10.0 / corners as f64, y + up + (k % 2) as f64 * 0.1);
        let ring = (0..=corners).map(|k| wave(k, 0.0)).chain((0..=corners).rev().map(|k| wave(k, 0.3))).chain([wave(0, 0.0)]).collect();
        (if i % 2 == 0 { "a" } else { "b" }, Geometry::Polygon(vec![vec![ring]]))
    };
    classed(s, "land", GeometryType::Polygon, &[("a", BLUE), ("b", BLUE)], (0..n).map(strip).collect());
}

#[test]
fn more_than_can_be_looked_at_is_said_and_touching_is_not_known() {
    let mut s = paper();
    // All 4,000 strips start at one place, so each box is compared with every other.
    strips(&mut s, 4_000, 2);
    let found = check(&mut s, json!({}));
    assert_eq!((pairs(&found), &found["problems"][0]["touching"]), (vec![pair("a", "b")], &Value::Null), "{found}");
    assert!(found["notChecked"][0]["reason"].as_str().unwrap().starts_with("it has too many polygons or corners"), "{found}");
    // And one with more polygons than are looked at.
    let shapes =
        (0..5_002).map(|i| (if i % 2 == 0 { "a" } else { "b" }, square(i as f64 * 2.0 % 300.0 - 150.0, (i / 150) as f64 * 2.0, 1.0)));
    classed(&mut s, "many", GeometryType::Polygon, &[("a", BLUE), ("b", BLUE)], shapes.collect());
    assert_eq!(check(&mut s, json!({}))["problems"][0]["touching"], Value::Null);
}

/// Cancel stops the search for polygons that touch while it is among boxes that overlap, and while
/// it is among the edges of two polygons.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_dense_search_stops_on_cancel() {
    use crate::cmd::reads::{read_ahead, read_land};
    use rustgis_analysis::control::Control;
    let combs = |s: &mut Session| {
        // Two combs of 400 teeth, one from the left and one from the right, each between the teeth
        // of the other: their edges overlap from left to right and never meet.
        let comb = |right: bool| {
            let teeth = (0..400).flat_map(|k| {
                let y = f64::from(k) * 2.0;
                [(9.0, y), (9.0, y + 0.5), (0.0, y + 0.5), (0.0, y + 2.0)]
            });
            let ring = teeth.chain([(-1.0, 800.0), (-1.0, 0.0), (9.0, 0.0)]);
            let place = |(x, y): (f64, f64)| if right { Coord::new(10.0 - x, y * 0.1 + 0.1) } else { Coord::new(x, y * 0.1) };
            Geometry::Polygon(vec![vec![ring.map(place).collect()]])
        };
        classed(s, "land", GeometryType::Polygon, &[("a", BLUE), ("b", BLUE)], vec![("a", comb(false)), ("b", comb(true))]);
    };
    let boxes = |s: &mut Session| strips(s, 3_000, 2);
    for (name, fill, looks) in [("boxes", &boxes as &dyn Fn(&mut Session), 700), ("edges", &combs, 100)] {
        let mut s = paper();
        fill(&mut s);
        let before = (serde_json::to_string(&s.project).unwrap(), s.undo_depth());
        let whole = Control::cancelled_at_look(u64::MAX);
        read_ahead(&mut s, "map.checkColors", &json!({})).unwrap().run(&whole).unwrap();
        assert!(whole.looked() > looks, "{name}: it looked at Cancel {} times", whole.looked());
        let control = Control::cancelled_at_look(looks);
        let read = read_ahead(&mut s, "map.checkColors", &json!({})).unwrap();
        let landed = read.run(&control).and_then(|read| read_land(&mut s, read));
        assert!(landed.is_err(), "{name}: {landed:?}");
        assert_eq!(control.looked(), looks, "{name}: it went on after Cancel");
        assert_eq!((serde_json::to_string(&s.project).unwrap(), s.undo_depth()), before);
    }
}

/// The desktop never compares on the window's thread: a script's line is prepared with it, and one
/// that can't be is refused.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_script_compares_off_the_window_thread() {
    use crate::cmd::reads::{read_ahead, read_land};
    use rustgis_analysis::control::Control;
    let mut s = paper();
    let shapes = vec![("a", square(0.0, 0.0, 1.0)), ("b", square(1.0, 0.0, 1.0))];
    classed(&mut s, "land", GeometryType::Polygon, &[("a", BLUE), ("b", BLUE)], shapes);
    let direct = check(&mut s, json!({"layer": "land"}));
    s.statistics_need_read_ahead(true);
    assert!(s.run("map.checkColors", &json!({})).unwrap_err().contains("background read queue"));
    let line = "map.checkColors {\"layer\": \"land\"}";
    let script = json!({"script": format!("{line}\nselect.all {{\"layer\": \"land\"}}\n{line}")});
    let read = read_ahead(&mut s, "script.run", &script).unwrap();
    assert!(read.reads());
    let read = read.run(&Control::new()).unwrap();
    let ran = read_land(&mut s, read).unwrap();
    assert_eq!((&ran["ran"][0]["result"], &ran["ran"][2]["result"]), (&direct, &direct), "{ran}");
    // Cancel stops it there too.
    let read = read_ahead(&mut s, "script.run", &script).unwrap().run(&Control::cancelled_once_started());
    assert!(read.and_then(|read| read_land(&mut s, read)).is_err());
    // A layer that changed while the script was prepared.
    let read = read_ahead(&mut s, "script.run", &script).unwrap().run(&Control::new()).unwrap();
    s.run("layer.transparency", &json!({"layer": "land", "value": 50})).unwrap();
    let e = read_land(&mut s, read).unwrap_err();
    assert!(e.contains("the layer changed"), "{e}");
    // After a line that changes the layer it isn't prepared.
    let script = json!({"script": format!("layer.transparency {{\"layer\": \"land\", \"value\": 20}}\n{line}")});
    let e = s.run("script.run", &script).unwrap_err();
    assert!(e.contains("before the lines that change layers"), "{e}");
}

#[test]
fn a_check_changes_nothing() {
    let mut s = world();
    s.run("layer.symbology", &json!({"layer": "Countries", "type": "unique", "field": "continent"})).unwrap();
    let before = (serde_json::to_string(&s.project).unwrap(), s.dirty(), s.undo_depth());
    let mark = s.notice_mark();
    check(&mut s, json!({"layer": "Countries"}));
    assert_eq!((serde_json::to_string(&s.project).unwrap(), s.dirty(), s.undo_depth()), before);
    assert!(s.notices_since(mark).is_empty(), "{:?}", s.notices_since(mark));
}

#[test]
fn wrong_parameters_are_refused() {
    let mut s = paper();
    classed(&mut s, "land", GeometryType::Polygon, &[("a", BLUE)], vec![("a", square(0.0, 0.0, 1.0))]);
    for (p, why) in [
        (json!({"vision": "tetrachromacy"}), "unknown colour vision"),
        (json!({"vision": []}), "at least one"),
        (json!({"vision": 3}), "colour vision's code"),
        (json!({"limit": 0}), "limit"),
        (json!({"layer": "nowhere"}), "nowhere"),
    ] {
        let e = s.run("map.checkColors", &p).unwrap_err();
        assert!(e.contains(why), "{p}: {e}");
    }
}
