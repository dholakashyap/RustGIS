//! `map.checkColors` (#6286): the colours of the map's symbols that are hard to tell apart, in
//! normal vision and as people with a colour vision deficiency see them. It changes nothing.
//!
//! Three checks:
//!
//! - `alike`: two classes of a Unique Values layer closer than [`ALIKE`];
//! - `contrast`: a line's or a marker's colours under [`CONTRAST`] against what is drawn under it;
//! - `area`: the same of a polygon's fill and outline.
//!
//! What is under a symbol is looked up in the layers below at a place of its features, so a road
//! is compared with the areas it crosses and not with every colour of the map. It is a check of the
//! symbols' colours, not of the drawn pixels: what it can't judge is named in `notChecked`.

use std::collections::{BTreeMap, HashMap, HashSet};

use rustgis_data::geometry::polygon_contains;
use rustgis_data::raster::{Crs, Reprojection};
use rustgis_data::{Dataset, Geometry, GeometryType, progress};
use rustgis_geom::{Coord, Extent};
use rustgis_map::color::Rgba;
use rustgis_map::effects::Blend;
use rustgis_map::fills::FillPattern;
use rustgis_map::symbology::{Marker, OTHER_VALUES, Renderer, Symbol};
use rustgis_map::view::ColorVision;
use rustgis_map::{Drawn, Layer, Map};
use serde_json::{Value, json};

use super::label_report::named;
use crate::{CmdResult, CommandSpec as C, Session};

/// The key the answer prepared on a thread is taken by.
const KEY: &str = "map.checkColors";

/// Two classes closer than this look alike: a hundredth of the way from black to white in OKLab
/// is 1, about half of what is just noticed side by side. Apart on a map, and small, colours need
/// several times that.
const ALIKE: f64 = 8.0;

/// The least contrast ratio of a graphical object with what is beside it (WCAG 2.2, 1.4.11).
const CONTRAST: f64 = 3.0;

/// The most classes of a layer compared with each other.
const MOST_CLASSES: usize = 500;

/// The most features of a class whose places are looked up in the layers below.
const MOST_PLACES: usize = 200;

/// A row that is in no class, as it isn't drawn.
const NO_CLASS: u32 = u32::MAX;

/// The most problems listed, and how many are without `limit`.
const MOST_LISTED: usize = 2000;
const LISTED: usize = 100;

/// Markers, or lines, this many times the size of the other are told apart by it.
const OTHER_SIZE: f32 = 1.5;
const OTHER_WIDTH: f32 = 2.0;

pub(super) fn command() -> C {
    C::new("map.checkColors", "Check Map Colors", "View › Accessibility", check)
        .scoped_read(crate::ScopedRead::Native)
        .read_ahead("Check Map Colors", true, prepare)
        .roles(&[])
        .effects(crate::policy::Effects::NONE)
        .view()
        .params(
            r#"{"layers"?: name|id|[names or ids] (none: every layer drawn at the map's scale), "vision"?: code|[codes] of map.colorVision to check with (normal, protanopia, deuteranopia and tritanopia; achromatopsia, as in a black and white print, only when given), "limit"?: 1 to 2000 (the most problems listed; 100)} → {problems: [{"check": "alike" (two classes of a Unique Values layer) | "contrast" (a line or marker and what is under it) | "area" (a polygon, its outline too, and what is under it), "layer", "layerId", "class": label | null, "color": text (#RRGGBB, as drawn), "other": {"layer", "layerId", "class", "color"} (the basemap: layer null), "value": the colour distance (alike: 0 to about 100) or contrast ratio (1 to 21), "needed": 8 or 3, "vision": where it is worst, "byVision": {code: value}, "touching"?: bool (alike polygons: some share a boundary), "features"?: how many of those "lookedUp"? (at most 200, spread over the "classFeatures"? of the class), "advice": text}], problemCount: all found, truncated: bool, notChecked: [{"layer", "layerId", "checks": ["alike" | "contrast" | "area"], "reason"}]}: classes that touch come first, then the worst; it judges the symbols' colours, not the drawn pixels, is no certificate of conformance, and changes nothing"#,
        )
}

/// What the answer is made from, taken where the command is asked.
struct Job {
    map: Map,
    /// The layers asked for, or all of them.
    layers: Option<Vec<u32>>,
    vision: Vec<ColorVision>,
    limit: usize,
}

impl Job {
    fn of(s: &Session, p: &Value) -> Result<Job, String> {
        let layers = match p.get("layers") {
            None | Some(Value::Null) => None,
            Some(given) => Some(named(s.map(), given)?),
        };
        let code = |v: &Value| {
            let code = v.as_str().ok_or("vision is a colour vision's code, or a list of them")?;
            ColorVision::from_code(code).ok_or_else(|| format!("unknown colour vision '{code}'"))
        };
        let mut vision = match p.get("vision") {
            None | Some(Value::Null) => ColorVision::ALL.into_iter().filter(|v| *v != ColorVision::Achromatopsia).collect(),
            Some(Value::Array(list)) if list.is_empty() => return Err("name at least one colour vision (\"vision\")".into()),
            Some(Value::Array(list)) => list.iter().map(code).collect::<Result<Vec<_>, String>>()?,
            Some(v) => vec![code(v)?],
        };
        let mut seen = Vec::new();
        vision.retain(|v| {
            !seen.contains(v) && {
                seen.push(*v);
                true
            }
        });
        let limit = match p.get("limit") {
            None | Some(Value::Null) => LISTED,
            Some(v) => v
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| (1..=MOST_LISTED).contains(n))
                .ok_or_else(|| format!("limit must be a whole number from 1 to {MOST_LISTED}"))?,
        };
        Ok(Job { map: s.map().detached(), layers, vision, limit })
    }

    fn asked(&self, l: &Layer) -> bool {
        self.layers.as_ref().is_none_or(|ids| ids.contains(&l.id))
    }
}

fn prepare(s: &mut Session, p: &Value, _: super::reads::ReadContext) -> Result<super::reads::Preparation, String> {
    let job = Job::of(s, p)?;
    let work = super::reads::ahead("Check Map Colors", KEY.into(), move || answer(&job));
    Ok(super::reads::Preparation { work: Some(work), ..Default::default() })
}

fn check(s: &mut Session, p: &Value) -> CmdResult {
    match super::reads::take::<CmdResult>(s, KEY) {
        Some(done) => done,
        // A script or the command line checks the map here.
        None => answer(&Job::of(s, p)?),
    }
}

/// A class of a layer as it is drawn: the one symbol of a layer without classes too.
struct Class {
    label: Option<String>,
    /// The colour it is known by, see-through as it is drawn; `None` when it draws nothing, or an
    /// image.
    color: Option<Rgba>,
    /// Every colour that can make it stand out: its strokes, or its fill and its outline.
    marks: Vec<Rgba>,
    /// A polygon's fill as it covers what is under it.
    fill: Option<Rgba>,
    /// A fill of lines or markers, which tell classes of one colour apart.
    patterned: bool,
    marker: Marker,
    size: f32,
    width: f32,
    /// Its drawn features.
    rows: Vec<usize>,
}

/// A layer whose colours can be judged.
struct Judged<'a> {
    layer: &'a Layer,
    kind: GeometryType,
    classes: Vec<Class>,
    /// Each row's class, or [`NO_CLASS`].
    class_of: Vec<u32>,
    /// From longitude/latitude to its own coordinates, and back.
    from_lonlat: Option<Reprojection>,
    to_lonlat: Option<Reprojection>,
}

impl Judged<'_> {
    /// The place of a row's class in `classes`; `None` when it isn't drawn.
    fn class_at(&self, row: usize) -> Option<usize> {
        self.class_of.get(row).filter(|c| **c != NO_CLASS).and_then(|c| usize::try_from(*c).ok())
    }

    /// Whether a polygon that was not read can lie at `place` (longitude/latitude): of a layer read
    /// in place only the view's features are here.
    fn may_miss(&self, place: Coord) -> bool {
        let Some(source) = &self.layer.source else { return false };
        source.info().is_none_or(|i| i.extent.is_empty() || i.extent.contains(place))
    }
}

/// One item of the drawing order.
enum Item<'a> {
    Judged(Box<Judged<'a>>),
    /// Colours there are not known: anywhere in the extent (longitude/latitude), or everywhere.
    Unknown(Option<Extent>),
}

/// What is drawn under a symbol at one place.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Under {
    /// The class of the layer at this place of the drawing order.
    Class(usize, usize),
    Basemap,
}

struct Problem {
    check: &'static str,
    touching: bool,
    /// How much of what is needed there is: the least first.
    share: f64,
    row: Value,
}

/// The problems found: all are counted, and no more are kept than are listed, with some to spare.
struct Found {
    kept: Vec<Problem>,
    count: usize,
    limit: usize,
}

impl Found {
    fn push(&mut self, p: Problem) {
        self.count += 1;
        self.kept.push(p);
        if self.kept.len() >= self.limit.saturating_mul(2) {
            self.cut();
        }
    }

    /// Classes that touch come first, then the worst of each check.
    fn cut(&mut self) {
        let first = |p: &Problem| (["alike", "contrast", "area"].iter().position(|c| *c == p.check), !p.touching);
        self.kept.sort_by(|a, b| first(a).cmp(&first(b)).then(a.share.total_cmp(&b.share)));
        self.kept.truncate(self.limit);
    }
}

fn answer(job: &Job) -> CmdResult {
    let scale = job.map.scale();
    let mut not_checked: Vec<Value> = Vec::new();
    let skip = |out: &mut Vec<Value>, l: &Layer, checks: &[&str], reason: &str| {
        if job.asked(l) {
            out.push(json!({"layer": l.name, "layerId": l.id, "checks": checks, "reason": reason}));
        }
    };
    let mut items: Vec<Item> = Vec::new();
    let order = job.map.draw_order();
    progress::begin(order.len().saturating_mul(2));
    for drawn in order {
        progress::step(1).map_err(|e| e.to_string())?;
        match drawn {
            Drawn::Tile(i) => {
                if let Some(t) = job.map.tiles.get(i).filter(|t| t.visible && t.opacity > 0.0) {
                    if job.layers.is_none() {
                        not_checked.push(json!({"layer": t.name, "layerId": null, "checks": ["contrast"], "reason": "map tiles: their colours are not looked at"}));
                    }
                    items.push(Item::Unknown(None));
                }
            }
            Drawn::Layer(i) => {
                let Some(l) = job.map.layers.get(i) else { continue };
                if !job.map.draws_at(l, scale) {
                    if job.layers.is_some() {
                        skip(&mut not_checked, l, &["alike", "contrast", "area"], "it is not drawn at the map's scale");
                    }
                    continue;
                }
                // Only what covers an area is looked at for the layers above it.
                if !job.asked(l) && !covers(l) {
                    continue;
                }
                match judged(&job.map, l, scale)? {
                    Ok(j) => {
                        if l.is_streamed() {
                            let check = if j.kind == GeometryType::Polygon { "area" } else { "contrast" };
                            let checks: &[&str] = if matches!(l.renderer, Renderer::Unique { .. }) { &["alike", check] } else { &[check] };
                            skip(&mut not_checked, l, checks, "it is read in place: only the features read for the view were checked");
                        }
                        items.push(Item::Judged(Box::new(j)));
                    }
                    Err(Some(why)) => {
                        skip(&mut not_checked, l, &["alike", "contrast", "area"], why);
                        if covers(l) {
                            // An inverted layer fills all that is outside its polygons.
                            items.push(Item::Unknown((!l.inverted).then(|| l.extent())));
                        }
                    }
                    // It has nothing to draw.
                    Err(None) => {}
                }
            }
        }
    }
    let paper = job.map.palette().1.with_alpha(255);
    let mut problems = Found { kept: Vec::new(), count: 0, limit: job.limit };
    for (at, item) in items.iter().enumerate() {
        progress::step(1).map_err(|e| e.to_string())?;
        let Item::Judged(j) = item else { continue };
        if !job.asked(j.layer) {
            continue;
        }
        if let Some(why) = alike(job, j, &items[at + 1..], paper, &mut problems)? {
            skip(&mut not_checked, j.layer, &["alike"], why);
        }
        let check = if j.kind == GeometryType::Polygon { "area" } else { "contrast" };
        let (looked, unknown) = contrast(job, j, &items, at, paper, &mut problems)?;
        if looked == 0 && j.classes.iter().any(|c| !c.marks.is_empty()) {
            let why = match j.to_lonlat {
                Some(_) => "none of its features looked up has a place on the globe",
                None => "its coordinates can't be converted to longitude and latitude",
            };
            skip(&mut not_checked, j.layer, &[check], why);
        }
        if unknown > 0 {
            let reason = format!(
                "{unknown} of the {looked} features looked up lie on an image, tiles, or a layer that is read in place or whose colours are not known"
            );
            skip(&mut not_checked, j.layer, &[check], &reason);
        }
    }
    problems.cut();
    let count = problems.count;
    let rows: Vec<Value> = problems.kept.into_iter().map(|p| p.row).collect();
    Ok(json!({"truncated": rows.len() < count, "problems": rows, "problemCount": count, "notChecked": not_checked}))
}

/// Whether a layer can change the colour under what is drawn above it: lines and points hide too
/// little to count, unless points are drawn together as a heat map or bins.
fn covers(l: &Layer) -> bool {
    l.is_raster() || l.graphics || l.geometry_type() == GeometryType::Polygon || l.heat_map().is_some() || l.bins_points()
}

/// A layer to judge, or why it can't be: `None` when it draws nothing.
type Judgement<'a> = Result<Judged<'a>, Option<&'static str>>;

/// The classes of a layer and the colours they are drawn in. The inner error says why they can't be
/// judged, or `None` when it draws nothing.
fn judged<'a>(map: &Map, l: &'a Layer, scale: f64) -> Result<Judgement<'a>, String> {
    let kind = l.geometry_type();
    if l.is_raster() {
        return Ok(Err(Some("it is an image: its colours are not looked at")));
    }
    if kind == GeometryType::None {
        return Ok(Err(None));
    }
    let by = &l.symbol_by;
    let by_expression = if kind == GeometryType::Polyline { by.stroke.is_some() } else { by.fill.is_some() || by.stroke.is_some() };
    let why = if by_expression {
        "it is coloured by an expression"
    } else if l.graphics {
        "its graphics have colours of their own"
    } else if l.blend != Blend::Normal || l.feature_blend != Blend::Normal {
        "it is blended with what is under it"
    } else if l.heat_map().is_some() || l.bins_points() || l.clusters().is_some() {
        "its points are drawn together, in other colours"
    } else if l.diagram.is_some() {
        "it draws charts"
    } else if l.inverted {
        "it fills the outside of its polygons"
    } else if l.extrusion.is_some() {
        "it is extruded, and shaded by its light"
    } else if l.tone.is_some() {
        "its tone is changed"
    } else {
        ""
    };
    if !why.is_empty() {
        return Ok(Err(Some(why)));
    }
    let ds = &l.dataset;
    let env = rustgis_data::query::Env::default().at_scale(Some(scale));
    let rows = l.drawn_rows_with_checked(scale, &env).map_err(|e| e.to_string())?;
    let classer = l.renderer.classer_with(ds, env);
    let opacity = map.layer_opacity(l);
    let mut classes: Vec<Class> = Vec::new();
    let mut places: HashMap<Option<usize>, usize> = HashMap::new();
    let mut class_of = vec![NO_CLASS; ds.features.len()];
    for row in (0..ds.features.len()).filter(|r| rows.get(*r).copied().unwrap_or(false)) {
        if row.is_multiple_of(1024) {
            progress::check().map_err(|e| e.to_string())?;
        }
        if !ds.features.has_geometry(row) {
            continue;
        }
        let key = l.renderer.class_key(ds, row, &classer);
        // A row in no class of Graduated Colors is drawn with the renderer's own symbol for it.
        let place = *places.entry(key).or_insert_with(|| {
            classes.push(class(l, kind, row, key, opacity));
            classes.len() - 1
        });
        if let Some(c) = classes.get_mut(place) {
            c.rows.push(row);
        }
        if let (Some(of), Ok(place)) = (class_of.get_mut(row), u32::try_from(place)) {
            *of = place;
        }
    }
    let from_lonlat = Crs::LonLat.to(ds.coord_crs()).ok();
    Ok(Ok(Judged { layer: l, kind, classes, class_of, from_lonlat, to_lonlat: ds.lonlat_conversion().ok() }))
}

/// The class `row` of a layer falls in (`key`), as its features are drawn.
fn class(l: &Layer, kind: GeometryType, row: usize, key: Option<usize>, opacity: f32) -> Class {
    let seen = |c: Rgba| c.with_alpha((f32::from(c.a()) * opacity).round().clamp(0.0, 255.0) as u8);
    let (symbol, strokes, fills) = l.renderer.style_fills_for(&l.dataset, row);
    let mut made = Class {
        label: label(&l.renderer, key),
        color: None,
        marks: Vec::new(),
        fill: None,
        patterned: false,
        marker: symbol.marker,
        size: symbol.size,
        width: symbol.stroke_width,
        rows: Vec::new(),
    };
    let outline = |s: &Symbol| (s.stroke_width > 0.0).then_some(s.stroke);
    match kind {
        GeometryType::Polyline => {
            let stack = strokes.unwrap_or(&l.line_strokes);
            if stack.is_empty() {
                made.marks.extend(outline(&symbol));
                made.color = symbol.shown_colour(kind);
            } else {
                // The last stroke is the one on top.
                made.marks.extend(stack.iter().map(|s| s.color.unwrap_or(symbol.stroke)));
                made.color = made.marks.last().copied();
                made.width = stack.iter().map(|s| s.width.unwrap_or(symbol.stroke_width)).fold(0.0, f32::max);
            }
        }
        GeometryType::Polygon => {
            let stack = fills.unwrap_or(&l.fill_layers);
            made.patterned = stack.iter().any(|f| !matches!(f.pattern, FillPattern::Solid));
            let fill = stack.last().and_then(|f| f.color).unwrap_or(symbol.fill);
            made.color = if fill.a() > 0 { Some(fill) } else { symbol.shown_colour(kind) };
            // Between a pattern's lines what is under it shows.
            made.fill = (!made.patterned && fill.a() > 0).then(|| seen(fill));
            made.marks.extend((fill.a() > 0).then_some(fill));
            made.marks.extend(strokes.unwrap_or(&l.line_strokes).iter().map(|s| s.color.unwrap_or(symbol.stroke)));
            made.marks.extend(outline(&symbol));
        }
        _ => {
            made.color = symbol.shown_colour(kind);
            if made.color.is_some() {
                made.marks.push(symbol.fill);
                made.marks.extend(outline(&symbol));
            }
        }
    }
    made.color = made.color.map(seen).filter(|c| c.a() > 0);
    made.marks = made.marks.iter().map(|c| seen(*c)).filter(|c| c.a() > 0).collect();
    made
}

/// A class's label as the legend gives it; `None` for a layer without classes.
fn label(renderer: &Renderer, key: Option<usize>) -> Option<String> {
    let key = key?;
    match renderer {
        Renderer::Unique { classes, class_labels, other_label, .. } => Some(match classes.get(key) {
            Some((value, _)) => class_labels.get(value).cloned().unwrap_or_else(|| value.clone()),
            None => other_label.clone().unwrap_or_else(|| OTHER_VALUES.to_string()),
        }),
        Renderer::Graduated { breaks, class_labels, min, .. } => class_labels.get(&key).cloned().or_else(|| {
            let from = key.checked_sub(1).and_then(|k| breaks.get(k)).unwrap_or(min);
            Some(rustgis_map::symbology::range_label(*from, *breaks.get(key)?))
        }),
        _ => None,
    }
}

/// `color` drawn over the opaque `under`.
fn over(color: Rgba, under: Rgba) -> Rgba {
    under.lerp(color.with_alpha(255), f64::from(color.a()) / 255.0)
}

/// What `of` gives two colours in each colour vision asked for, and the least of them.
fn by_vision(vision: &[ColorVision], of: impl Fn(ColorVision) -> f64) -> (Value, ColorVision, f64) {
    let mut all = serde_json::Map::new();
    let mut worst = (ColorVision::Normal, f64::INFINITY);
    for v in vision {
        let value = of(*v);
        all.insert(v.code().into(), json!(tenth(value)));
        if value < worst.1 {
            worst = (*v, value);
        }
    }
    (Value::Object(all), worst.0, worst.1)
}

/// Rounded down to a tenth, so a value just under what is needed doesn't read as enough.
fn tenth(v: f64) -> f64 {
    (v * 10.0).floor() / 10.0
}

/// The classes of a Unique Values layer that look alike. It gives why they weren't compared, or
/// only roughly.
fn alike(job: &Job, j: &Judged, below: &[Item], paper: Rgba, out: &mut Found) -> Result<Option<&'static str>, String> {
    if !matches!(j.layer.renderer, Renderer::Unique { .. }) {
        return Ok(None);
    }
    if j.classes.len() > MOST_CLASSES {
        return Ok(Some("it has more than 500 classes"));
    }
    let see_through = j.classes.iter().any(|c| c.color.is_some_and(|c| c.a() < 255));
    if see_through && below.iter().any(|i| matches!(i, Item::Unknown(_))) {
        return Ok(Some("it is see-through, over an image, tiles or a layer whose colours are not known"));
    }
    let areas = |i: &Item| matches!(i, Item::Judged(u) if u.classes.iter().any(|c| c.fill.is_some() || c.patterned));
    let roughly = (see_through && below.iter().any(areas))
        .then_some("it is see-through: its classes were compared as they look on the basemap, not on the areas under them");
    let mut pairs = Vec::new();
    for (a, first) in j.classes.iter().enumerate() {
        progress::check().map_err(|e| e.to_string())?;
        for (b, second) in j.classes.iter().enumerate().skip(a + 1) {
            let (Some(one), Some(two)) = (first.color, second.color) else { continue };
            if told_apart(j.kind, first, second) {
                continue;
            }
            let (one, two) = (over(one, paper), over(two, paper));
            if apart(job, one, two).2 < ALIKE {
                pairs.push((a, b, one, two));
            }
        }
    }
    let touching = if j.kind == GeometryType::Polygon { touching(j, pairs.iter().map(|p| (p.0, p.1)).collect())? } else { HashSet::new() };
    for (a, b, one, two) in pairs {
        let (all, vision, value) = apart(job, one, two);
        let (Some(first), Some(second)) = (j.classes.get(a), j.classes.get(b)) else { continue };
        let touch = touching.contains(&(a, b));
        let mut row = json!({
            "check": "alike", "layer": j.layer.name, "layerId": j.layer.id, "class": first.label, "color": one.hex(),
            "other": {"layer": j.layer.name, "layerId": j.layer.id, "class": second.label, "color": two.hex()},
            "value": tenth(value), "needed": ALIKE, "vision": vision.code(), "byVision": all,
            "advice": match j.kind {
                GeometryType::Polygon => "make one of them clearly lighter or darker, or give it a pattern",
                GeometryType::Polyline => "make one of them clearly lighter or darker, or at least twice as wide",
                _ => "make one of them clearly lighter or darker, or give it another marker",
            },
        });
        if j.kind == GeometryType::Polygon {
            row["touching"] = json!(touch);
        }
        out.push(Problem { check: "alike", touching: touch, share: value / ALIKE, row });
    }
    Ok(roughly)
}

/// How far apart two colours are in each colour vision asked for, and in the worst of them.
fn apart(job: &Job, one: Rgba, two: Rgba) -> (Value, ColorVision, f64) {
    by_vision(&job.vision, |v| v.simulate(one).distance(v.simulate(two)))
}

/// Whether two classes differ in something other than their colour.
fn told_apart(kind: GeometryType, a: &Class, b: &Class) -> bool {
    // One of no width or size isn't seen, so it doesn't differ in it.
    let times = |a: f32, b: f32, most: f32| a.min(b) > 0.0 && a.max(b) >= a.min(b) * most;
    match kind {
        GeometryType::Polygon => a.patterned || b.patterned,
        GeometryType::Polyline => times(a.width, b.width, OTHER_WIDTH),
        _ => a.marker != b.marker || times(a.size, b.size, OTHER_SIZE),
    }
}

/// Which of the `pairs` of classes have polygons that share a boundary or overlap.
fn touching(j: &Judged, pairs: HashSet<(usize, usize)>) -> Result<HashSet<(usize, usize)>, String> {
    let mut found = HashSet::new();
    let ds = &j.layer.dataset;
    let mut with: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (a, b) in &pairs {
        with.entry(*a).or_default().push(*b);
    }
    for (a, others) in with {
        let Some(first) = j.classes.get(a) else { continue };
        for row in &first.rows {
            progress::check().map_err(|e| e.to_string())?;
            if others.iter().all(|b| found.contains(&(a, *b))) {
                break;
            }
            let Some(g) = ds.features.row(*row).and_then(|r| r.geometry()) else { continue };
            for near in j.layer.rows_touching(&g.extent()) {
                let Some(b) = j.class_at(near).filter(|b| others.contains(b) && !found.contains(&(a, *b))) else { continue };
                if ds.features.row(near).and_then(|r| r.geometry()).is_some_and(|n| meet(&g, &n)) {
                    found.insert((a, b));
                }
            }
        }
    }
    Ok(found)
}

/// Whether two polygons share a part of their boundaries, a corner, or an area. Neighbours are
/// often drawn from the same corners, but not always: a corner on the other's edge counts too.
fn meet(a: &Geometry, b: &Geometry) -> bool {
    let (one, two) = (a.extent(), b.extent());
    if !one.intersects(&two) {
        return false;
    }
    // A millionth of their size: what rounding leaves between two copies of an edge.
    let near = one.width().max(one.height()).max(two.width()).max(two.height()) * 1e-6;
    let within = |g: &Geometry, reach: &Extent| -> Vec<(Coord, Coord)> {
        edges(g).filter(|(p, q)| reach.intersects(&Extent::from_points(*p, *q))).collect()
    };
    let on = |of: &Geometry, other: &Geometry, reach: Extent| {
        let edges = within(other, &reach);
        corners(of)
            .filter(|c| c.x >= reach.min_x - near && c.x <= reach.max_x + near && c.y >= reach.min_y - near && c.y <= reach.max_y + near)
            .any(|c| edges.iter().any(|(p, q)| off(c, *p, *q) <= near) || holds(other, c))
    };
    let reach = |e: &Extent| {
        let mut e = *e;
        e.expand(Coord::new(e.min_x - near, e.min_y - near));
        e.expand(Coord::new(e.max_x + near, e.max_y + near));
        e
    };
    // Two that cross have an area in common, though no corner of one need be in the other.
    let crossed = || {
        let others = within(b, &one);
        within(a, &two).iter().any(|e| others.iter().any(|o| cross(*e, *o)))
    };
    on(a, b, reach(&one)) || on(b, a, reach(&two)) || crossed()
}

/// Whether two edges cross inside both of them.
fn cross((a, b): (Coord, Coord), (c, d): (Coord, Coord)) -> bool {
    let side = |p: Coord, q: Coord, r: Coord| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
}

fn rings(g: &Geometry) -> impl Iterator<Item = &Vec<Coord>> {
    let parts: &[Vec<Vec<Coord>>] = if let Geometry::Polygon(p) = g { p } else { &[] };
    parts.iter().flatten()
}

fn corners(g: &Geometry) -> impl Iterator<Item = Coord> {
    rings(g).flatten().copied()
}

fn edges(g: &Geometry) -> impl Iterator<Item = (Coord, Coord)> {
    rings(g).flat_map(|r| r.windows(2)).filter_map(|w| if let [a, b] = w { Some((*a, *b)) } else { None })
}

fn holds(g: &Geometry, c: Coord) -> bool {
    matches!(g, Geometry::Polygon(parts) if parts.iter().any(|rings| polygon_contains(rings, c)))
}

/// How far `c` is from the edge from `p` to `q`.
fn off(c: Coord, p: Coord, q: Coord) -> f64 {
    let (dx, dy) = (q.x - p.x, q.y - p.y);
    let long = dx * dx + dy * dy;
    let t = if long > 0.0 { (((c.x - p.x) * dx + (c.y - p.y) * dy) / long).clamp(0.0, 1.0) } else { 0.0 };
    (c.x - p.x - t * dx).hypot(c.y - p.y - t * dy)
}

/// The classes of a layer that don't stand out from what is under them. Gives how many features
/// were looked up, and how many of those lie on colours that aren't known.
fn contrast(job: &Job, j: &Judged, items: &[Item], at: usize, paper: Rgba, out: &mut Found) -> Result<(usize, usize), String> {
    let (mut looked, mut unknown) = (0, 0);
    let check = if j.kind == GeometryType::Polygon { "area" } else { "contrast" };
    let Some(to) = &j.to_lonlat else { return Ok((0, 0)) };
    for class in j.classes.iter().filter(|c| c.color.is_some() && !c.marks.is_empty()) {
        // What each feature lies on, by what is on top there and its colour.
        let mut on: BTreeMap<(Under, [u8; 4]), usize> = BTreeMap::new();
        let before = looked;
        for row in class.rows.iter().step_by(class.rows.len().div_ceil(MOST_PLACES).max(1)) {
            progress::check().map_err(|e| e.to_string())?;
            let place = j.layer.dataset.features.row(*row).and_then(|r| r.geometry()).and_then(|g| place(&g)).and_then(|c| to.point(c));
            let Some(place) = place else { continue };
            looked += 1;
            match under(items, at, place, paper) {
                Some((what, color)) => *on.entry((what, color.0)).or_default() += 1,
                None => unknown += 1,
            }
        }
        for ((what, color), features) in on {
            let beneath = Rgba(color);
            let ratio = |v: ColorVision| {
                let seen = class.marks.iter().map(|m| v.simulate(over(*m, beneath)).contrast(v.simulate(beneath)));
                seen.fold(1.0, f64::max)
            };
            let (all, vision, value) = by_vision(&job.vision, ratio);
            if value >= CONTRAST {
                continue;
            }
            let (layer, id, name) = match what {
                Under::Basemap => (None, None, None),
                Under::Class(i, c) => match items.get(i) {
                    Some(Item::Judged(u)) => {
                        (Some(u.layer.name.as_str()), Some(u.layer.id), u.classes.get(c).and_then(|c| c.label.clone()))
                    }
                    _ => (None, None, None),
                },
            };
            out.push(Problem {
                check,
                touching: false,
                share: value / CONTRAST,
                row: json!({
                    "check": check, "layer": j.layer.name, "layerId": j.layer.id, "class": class.label,
                    "color": class.color.map(|c| over(c, beneath).hex()),
                    "other": {"layer": layer, "layerId": id, "class": name, "color": beneath.hex()},
                    "value": tenth(value), "needed": CONTRAST, "vision": vision.code(), "byVision": all,
                    "features": features, "lookedUp": looked - before, "classFeatures": class.rows.len(),
                    "advice": match j.kind {
                        GeometryType::Polygon => "give it an outline that stands out, or a darker or lighter fill",
                        GeometryType::Polyline => "make it darker or lighter, or put a wider line of another colour under it",
                        _ => "make it darker or lighter, or give it an outline that stands out",
                    },
                }),
            });
        }
    }
    Ok((looked, unknown))
}

/// A place a feature is at: the middle vertex of a line, a point inside a polygon.
fn place(g: &Geometry) -> Option<Coord> {
    rustgis_analysis::point_inside(g).filter(|c| c.is_finite())
}

/// What is drawn under item `at` at a place (longitude/latitude): what is on top there, and the
/// colour everything under it makes. `None` where that isn't known.
fn under(items: &[Item], at: usize, place: Coord, paper: Rgba) -> Option<(Under, Rgba)> {
    let mut top = None;
    let mut fills: Vec<Rgba> = Vec::new();
    for (i, item) in items.iter().enumerate().skip(at + 1) {
        match item {
            Item::Unknown(None) => return None,
            Item::Unknown(Some(e)) if e.contains(place) => return None,
            Item::Judged(j) if j.kind == GeometryType::Polygon => {
                if j.may_miss(place) {
                    return None;
                }
                let Some(own) = j.from_lonlat.as_ref()?.point(place) else { continue };
                // The last row is drawn on top.
                let rows = j.layer.rows_touching(&Extent::from_points(own, own));
                for row in rows.into_iter().rev() {
                    let Some(c) = j.class_at(row) else { continue };
                    let Some(class) = j.classes.get(c).filter(|c| c.fill.is_some() || c.patterned) else { continue };
                    if !row_holds(&j.layer.dataset, row, own) {
                        continue;
                    }
                    // Under a pattern lies one colour here and another there.
                    let fill = class.fill?;
                    top.get_or_insert(Under::Class(i, c));
                    fills.push(fill);
                    if fill.a() == 255 {
                        return Some((top?, blended(&fills, paper)));
                    }
                }
            }
            _ => {}
        }
    }
    Some((top.unwrap_or(Under::Basemap), blended(&fills, paper)))
}

fn row_holds(ds: &Dataset, row: usize, c: Coord) -> bool {
    ds.features.row(row).and_then(|r| r.geometry()).is_some_and(|g| holds(&g, c))
}

/// The colour `fills`, the topmost first, make over `paper`.
fn blended(fills: &[Rgba], paper: Rgba) -> Rgba {
    fills.iter().rev().fold(paper, |under, fill| over(*fill, under))
}
