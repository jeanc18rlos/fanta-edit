//! Styles beside a design: `page.fss` holds the plain attributes
//! ([`crate::plain`]) that layers share, one rule per layer name (spec 0017).
//!
//! ```text
//! page.fnx   import "./page.fss";  <Frame name="Member row">…
//! page.fss   .member-row { layout: row; gap: 12; }
//! ```
//!
//! Only files are split in two. On read [`join`] writes each rule's values into
//! the tags it selects and keeps the stylesheet as `//fss` lines after the
//! source; every layer above sees that one text. On save [`split`] takes them
//! apart again. So a canvas edit of one layer stays with that layer, an edit of
//! all a rule selects changes the rule, and an edit of the rule changes them all.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use serde_json::Value;

use crate::convert::FnxError;
use crate::plain::{BORDER, LAYOUT, identical, plain_attributes};
use crate::source::{OpenTagLayout, SourceScanner};

/// Starts the stylesheet a joined text carries, one `//fss` line per line.
const TAIL: &str = "\n//fss\n";
const TAIL_LINE: &str = "//fss ";

/// The properties a fresh stylesheet holds, in the order it lists them, each
/// with its attribute. `align` is the flow of a frame and the lines of a text.
const PROPERTIES: &[(&str, &str)] = &[
    ("layout", "layout"),
    ("width", "width"),
    ("height", "height"),
    ("hug", "hug"),
    ("min-width", "min_width"),
    ("max-width", "max_width"),
    ("min-height", "min_height"),
    ("max-height", "max_height"),
    ("grow", "grow"),
    ("align-self", "align_self"),
    ("absolute", "absolute"),
    ("gap", "gap"),
    ("padding", "padding"),
    ("align", "align"),
    ("justify", "justify"),
    ("wrap", "wrap"),
    ("background", "background"),
    ("fill", "fill"),
    ("border", "border"),
    ("border-top", "border_top"),
    ("border-right", "border_right"),
    ("border-bottom", "border_bottom"),
    ("border-left", "border_left"),
    ("stroke", "stroke"),
    ("border-radius", "corner_radius"),
    ("typography", "typography"),
    ("font-family", "font_family"),
    ("font-size", "font_size"),
    ("font-weight", "font_weight"),
    ("font-italic", "font_italic"),
    ("line-height", "line_height"),
    ("letter-spacing", "letter_spacing"),
    ("color", "color"),
    ("text-align", "align"),
];

struct Declaration {
    property: &'static str,
    attribute: &'static str,
    /// The attribute's value as a tag spells it: `{12}`, `"row"`.
    value: String,
    /// The whole declaration in the stylesheet, and its value alone.
    whole: Range<usize>,
    text: Range<usize>,
}

struct Rule {
    classes: Vec<String>,
    declarations: Vec<Declaration>,
    whole: Range<usize>,
}

/// The class of a layer's name: `"Member row"` is `.member-row`.
fn class_of(name: &str) -> Option<String> {
    let mut class = String::new();
    for character in name.chars().flat_map(char::to_lowercase) {
        if character.is_alphanumeric() {
            class.push(character);
        } else if !class.is_empty() && !class.ends_with('-') {
            class.push('-');
        }
    }
    let class = class.trim_end_matches('-');
    (!class.is_empty()).then(|| class.to_owned())
}

/// Check a stylesheet on its own, to point at a problem in its file.
pub fn check_styles(styles: &str) -> Result<(), FnxError> {
    parse(styles).map(|_| ())
}

fn parse(styles: &str) -> Result<Vec<Rule>, FnxError> {
    let mut reader = Reader {
        text: styles,
        at: 0,
    };
    let mut rules = Vec::new();
    loop {
        reader.skip()?;
        if reader.rest().is_empty() {
            return Ok(rules);
        }
        let start = reader.at;
        let mut classes = Vec::new();
        loop {
            reader.skip()?;
            reader.expect('.', "a rule starts with the name of a layer, `.member-row`")?;
            classes.push(reader.word()?);
            reader.skip()?;
            match reader.rest().chars().next() {
                Some(',') => reader.at += 1,
                Some(':' | '[') => {
                    return Err(reader
                        .error("states and property values in a selector are not supported yet"));
                }
                _ => break,
            }
        }
        reader.expect('{', "`{` opens the rule")?;
        let mut declarations: Vec<Declaration> = Vec::new();
        loop {
            reader.skip()?;
            if reader.take('}') {
                break;
            }
            let whole = reader.at;
            let name = reader.word()?;
            let Some(&(property, attribute)) =
                PROPERTIES.iter().find(|(property, _)| *property == name)
            else {
                reader.at = whole;
                return Err(reader.error(&format!("there is no property `{name}`")));
            };
            reader.skip()?;
            reader.expect(':', "`:` follows a property")?;
            reader.skip()?;
            let text = reader.at;
            let Some(length) = reader.rest().find([';', '}', '{']) else {
                return Err(reader.error("the rule is not closed with `}`"));
            };
            let raw = reader.rest().get(..length).unwrap_or_default().trim_end();
            let value = attribute_value(attribute, raw)
                .ok_or_else(|| reader.error(&format!("`{raw}` is not a value for `{property}`")))?;
            let end = text + raw.len();
            reader.at = text + length;
            reader.take(';');
            if declarations
                .iter()
                .any(|declaration| declaration.property == property)
            {
                reader.at = whole;
                return Err(reader.error(&format!("`{property}` is in this rule twice")));
            }
            declarations.push(Declaration {
                property,
                attribute,
                value,
                whole: whole..reader.at,
                text: text..end,
            });
        }
        rules.push(Rule {
            classes,
            declarations,
            whole: start..reader.at,
        });
    }
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        self.text.get(self.at..).unwrap_or_default()
    }

    fn error(&self, message: &str) -> FnxError {
        let before = self.text.get(..self.at).unwrap_or_default();
        let line = before.matches('\n').count() + 1;
        let column = before
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .chars()
            .count()
            + 1;
        FnxError::Parse(format!("line {line}, column {column}: {message}"))
    }

    fn skip(&mut self) -> Result<(), FnxError> {
        loop {
            let rest = self.rest();
            self.at += rest.len() - rest.trim_start().len();
            let rest = self.rest();
            let length = if rest.starts_with("//") {
                rest.find('\n').unwrap_or(rest.len())
            } else if rest.starts_with("/*") {
                match rest.find("*/") {
                    Some(end) => end + 2,
                    None => return Err(self.error("the comment is not closed")),
                }
            } else {
                return Ok(());
            };
            self.at += length;
        }
    }

    fn take(&mut self, character: char) -> bool {
        let found = self.rest().starts_with(character);
        if found {
            self.at += character.len_utf8();
        }
        found
    }

    fn expect(&mut self, character: char, message: &str) -> Result<(), FnxError> {
        if self.take(character) {
            Ok(())
        } else {
            Err(self.error(message))
        }
    }

    fn word(&mut self) -> Result<String, FnxError> {
        let rest = self.rest();
        let length = rest
            .find(|character: char| !(character.is_alphanumeric() || "-_".contains(character)))
            .unwrap_or(rest.len());
        if length == 0 {
            return Err(self.error("a name is missing here"));
        }
        self.at += length;
        Ok(rest.get(..length).unwrap_or_default().to_owned())
    }
}

/// `12 24` as `{[12, 24]}`, `row` as `"row"`.
fn attribute_value(attribute: &str, text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    if let Some(quoted) = text.strip_prefix('"') {
        let inner = quoted.strip_suffix('"')?;
        return serde_json::to_string(inner).ok();
    }
    if attribute == "font_family" {
        return serde_json::to_string(text).ok();
    }
    let numbers: Vec<&str> = text.split_whitespace().collect();
    if numbers.iter().all(|number| is_number(number)) {
        return match (attribute, numbers.as_slice()) {
            ("padding", [both, sides]) => Some(format!("{{[{both}, {sides}]}}")),
            ("padding", [top, sides, bottom]) => {
                Some(format!("{{[{top}, {sides}, {bottom}, {sides}]}}"))
            }
            ("padding", [top, right, bottom, left]) => {
                Some(format!("{{[{top}, {right}, {bottom}, {left}]}}"))
            }
            (_, [number]) => Some(format!("{{{number}}}")),
            _ => None,
        };
    }
    match text {
        "true" | "false" => Some(format!("{{{text}}}")),
        _ => serde_json::to_string(text).ok(),
    }
}

/// Whether JSON reads it, so that it can stand in a tag: not `inf` or `.5`.
fn is_number(text: &str) -> bool {
    serde_json::from_str::<serde_json::Number>(text).is_ok()
}

/// The inverse of [`attribute_value`]; `None` when a stylesheet cannot say it.
fn style_value(attribute: &str, value: &str) -> Option<String> {
    let text = match serde_json::from_str::<Value>(inner(value)).ok()? {
        Value::String(text) => text,
        Value::Number(_) | Value::Bool(_) => inner(value).trim().to_owned(),
        Value::Array(items) if items.iter().all(Value::is_number) => inner(value)
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .split(',')
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(" "),
        _ => return None,
    };
    let readable = !text.contains(['\n', ';', '{', '}', '"'])
        && !text.contains("/*")
        && !text.contains("//")
        && text.trim() == text;
    (readable && same(attribute, &attribute_value(attribute, &text)?, value)).then_some(text)
}

fn inner(value: &str) -> &str {
    value
        .strip_prefix('{')
        .and_then(|value| value.strip_suffix('}'))
        .unwrap_or(value)
}

/// Whether two spellings of an attribute fold into the same document. The
/// plain lengths become floats; a corner radius is stored as it is written.
fn same(attribute: &str, left: &str, right: &str) -> bool {
    fn floats(value: Value) -> Value {
        match value {
            Value::Number(number) => number
                .as_f64()
                .map_or(Value::Number(number), |number| serde_json::json!(number)),
            Value::Array(items) => Value::Array(items.into_iter().map(floats).collect()),
            value => value,
        }
    }
    let (Ok(mut left), Ok(mut right)) = (
        serde_json::from_str(inner(left)),
        serde_json::from_str(inner(right)),
    ) else {
        return left == right;
    };
    if attribute != "corner_radius" {
        (left, right) = (floats(left), floats(right));
    }
    identical(&left, &right)
}

/// One opening tag of the source.
struct Tag {
    open: Range<usize>,
    layout: OpenTagLayout,
    class: Option<String>,
}

fn tags(source: &str) -> Result<Vec<Tag>, FnxError> {
    let mut tags = Vec::new();
    for span in SourceScanner::new(source).scan()? {
        let opening = source.get(span.open.clone()).unwrap_or_default();
        let layout = OpenTagLayout::parse(opening)?;
        let class = layout
            .attrs
            .get("name")
            .and_then(|name| opening.get(name.value.clone()))
            .and_then(|name| serde_json::from_str::<String>(inner(name)).ok())
            .and_then(|name| class_of(&name));
        tags.push(Tag {
            open: span.open,
            layout,
            class,
        });
    }
    tags.sort_by_key(|tag| tag.open.start);
    Ok(tags)
}

impl Tag {
    fn states(&self, attribute: &str) -> bool {
        self.layout.attrs.contains_key(attribute)
    }

    fn value<'a>(&self, source: &'a str, attribute: &str) -> Option<&'a str> {
        let span = &self.layout.attrs.get(attribute)?.value;
        source.get(self.open.start + span.start..self.open.start + span.end)
    }

    /// Whether the property means anything on this tag.
    fn takes(&self, property: &str, attribute: &str) -> bool {
        let tag = self.layout.tag.as_str();
        let shape = ["Rect", "Ellipse", "Vector"].contains(&tag);
        match property {
            "text-align" => ["Text", "TextPath"].contains(&tag),
            "align" => tag == "Frame",
            "border-radius" => tag == "Frame" || shape || ["Image", "Video"].contains(&tag),
            "width" | "height" => tag != "Vector",
            _ => plain_attributes(if shape { "Vector" } else { tag }).any(|name| name == attribute),
        }
    }

    /// Whether the tag says the same in a way a rule's value would contradict.
    /// `flows` is whether the tag lays out its children.
    fn overrides(&self, attribute: &str, flows: bool) -> bool {
        if BORDER.contains(&attribute) {
            return self.states("strokes")
                || BORDER
                    .iter()
                    .any(|other| *other != attribute && self.states(other));
        }
        match attribute {
            "fill" => self.states("fills"),
            "background" => self.states("background_fills"),
            "width" | "height" => self.states("clip_size") || self.states("local_size"),
            "layout" => self.states("auto_layout"),
            _ => LAYOUT.contains(&attribute) && self.layout.tag == "Frame" && !flows,
        }
    }
}

/// The declarations that reach a tag, by attribute; the last rule wins.
fn reaching<'a>(
    tag: &Tag,
    rules: &'a [Rule],
) -> BTreeMap<&'static str, (usize, usize, &'a Declaration)> {
    let mut found = BTreeMap::new();
    let Some(class) = &tag.class else {
        return found;
    };
    for (rule_index, rule) in rules.iter().enumerate() {
        if !rule.classes.contains(class) {
            continue;
        }
        for (index, declaration) in rule.declarations.iter().enumerate() {
            if tag.takes(declaration.property, declaration.attribute) {
                found.insert(declaration.attribute, (rule_index, index, declaration));
            }
        }
    }
    found
}

fn import_line(file: &str) -> String {
    format!("import \"./{file}\";")
}

/// Whether the source asks for the stylesheet beside it.
pub fn imports_styles(source: &str, file: &str) -> bool {
    let line = import_line(file);
    source
        .lines()
        .take_while(|line| !line.trim_start().starts_with('<'))
        .any(|found| found.trim() == line)
}

/// One text of a source and its stylesheet. Its lines are the source's.
pub fn join(source: &str, styles: &str) -> Result<String, FnxError> {
    let rules = parse(styles)?;
    let mut joined = String::with_capacity(source.len() + styles.len() * 2);
    let mut copied = 0;
    for tag in tags(source)? {
        let reaching = reaching(&tag, &rules);
        let layout = tag.value(source, "layout").or_else(|| {
            reaching
                .get("layout")
                .map(|(_, _, layout)| layout.value.as_str())
        });
        let flows = tag.states("auto_layout") || layout.is_some_and(|layout| layout != "\"free\"");
        let at = tag.open.start + tag.layout.insert_at;
        joined.push_str(source.get(copied..at).unwrap_or_default());
        copied = at;
        for (attribute, (_, _, declaration)) in reaching {
            if !tag.states(attribute) && !tag.overrides(attribute, flows) {
                joined.push_str(&format!(" {attribute}={}", declaration.value));
            }
        }
    }
    joined.push_str(source.get(copied..).unwrap_or_default());
    Ok(with_tail(joined, styles))
}

fn with_tail(mut source: String, styles: &str) -> String {
    source.push_str(TAIL);
    for line in styles.split('\n') {
        source.push_str(TAIL_LINE);
        source.push_str(line);
        source.push('\n');
    }
    source
}

/// The source and the stylesheet text inside a joined one.
fn tail_of(joined: &str) -> Option<(&str, String)> {
    let at = joined.rfind(TAIL)?;
    let lines: Option<Vec<&str>> = joined
        .get(at + TAIL.len()..)?
        .strip_suffix('\n')?
        .split('\n')
        .map(|line| line.strip_prefix(TAIL_LINE))
        .collect();
    Some((joined.get(..at)?, lines?.join("\n")))
}

/// What a tag writes to have none of a rule's value, where a tag can say so
/// and means exactly what a tag without the attribute does.
fn reset(attribute: &str) -> Option<&'static str> {
    Some(match attribute {
        "layout" => "\"free\"",
        "gap" | "padding" | "letter_spacing" => "{0}",
        "justify" | "align" => "\"start\"",
        "wrap" | "font_italic" => "{false}",
        "background" => "\"none\"",
        "font_family" => "\"Inter\"",
        "font_size" => "{16}",
        "font_weight" => "{400}",
        "line_height" => "{1.2}",
        _ => return None,
    })
}

/// Take a joined text apart. `None` when it carries no stylesheet, or when
/// nothing of it is left. What would not read back as the same design stays in
/// the source.
pub fn split(joined: &str, file: &str) -> Result<Option<(String, String)>, FnxError> {
    let Some((source, styles)) = tail_of(joined) else {
        return Ok(None);
    };
    let parts = split_values(source, &styles)?;
    if reads_back(source, &parts)? {
        return Ok((!parse(&parts.1)?.is_empty()).then_some(parts));
    }
    // An edit the rules cannot follow: write them afresh from the source.
    let plain = without_import(source, file);
    match derive(&plain, file)? {
        Some(joined) => split_fresh(&joined),
        None => Ok(None),
    }
}

fn split_fresh(joined: &str) -> Result<Option<(String, String)>, FnxError> {
    let Some((source, styles)) = tail_of(joined) else {
        return Ok(None);
    };
    let parts = split_values(source, &styles)?;
    Ok(reads_back(source, &parts)?.then_some(parts))
}

/// The source alone, its styles in its tags, for when [`split`] has none to
/// put in a file.
pub fn without_styles(joined: &str, file: &str) -> String {
    match tail_of(joined) {
        Some((source, _)) => without_import(source, file),
        None => joined.to_owned(),
    }
}

fn without_import(source: &str, file: &str) -> String {
    let line = import_line(file);
    let mut seen = false;
    source
        .split_inclusive('\n')
        .filter(|found| {
            let import = !seen && found.trim() == line;
            seen |= import;
            !import
        })
        .collect()
}

fn reads_back(source: &str, (split, styles): &(String, String)) -> Result<bool, FnxError> {
    let rejoined = join(split, styles)?;
    let Some((rejoined, _)) = tail_of(&rejoined) else {
        return Ok(false);
    };
    let (Ok(before), Ok(after)) = (crate::parse_doc(source), crate::parse_doc(rejoined)) else {
        return Ok(false);
    };
    Ok(before == after)
}

fn split_values(source: &str, styles: &str) -> Result<(String, String), FnxError> {
    let rules = parse(styles)?;
    let tags = tags(source)?;
    // Which tags each declaration reaches, by rule and position in it.
    let mut selected: BTreeMap<(usize, usize), Vec<(usize, &Declaration)>> = BTreeMap::new();
    for (index, tag) in tags.iter().enumerate() {
        let flows = tag.states("auto_layout")
            || tag
                .value(source, "layout")
                .is_some_and(|layout| layout != "\"free\"");
        for (attribute, (rule, position, declaration)) in reaching(tag, &rules) {
            if !tag.overrides(attribute, flows) {
                selected
                    .entry((rule, position))
                    .or_default()
                    .push((index, declaration));
            }
        }
    }
    let mut removed: BTreeMap<usize, BTreeSet<&str>> = BTreeMap::new();
    let mut added: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut dropped: BTreeMap<usize, Vec<Range<usize>>> = BTreeMap::new();
    for ((rule, _), tags_of_one) in &selected {
        let Some((_, declaration)) = tags_of_one.first() else {
            continue;
        };
        let attribute = declaration.attribute;
        let values: Vec<(usize, Option<&str>)> = tags_of_one
            .iter()
            .filter_map(|(index, _)| Some((*index, tags.get(*index)?.value(source, attribute))))
            .collect();
        if values.iter().any(|(_, value)| value.is_none()) && reset(attribute).is_none() {
            dropped
                .entry(*rule)
                .or_default()
                .push(declaration.whole.clone());
            continue;
        }
        // Every layer it selects changed alike: so did the rule.
        let shared = values
            .iter()
            .map(|(_, value)| *value)
            .reduce(|one, next| match (one, next) {
                (Some(one), Some(next)) if same(attribute, one, next) => Some(one),
                _ => None,
            })
            .flatten();
        let mut value = declaration.value.as_str();
        if let Some(shared) = shared
            && !same(attribute, shared, value)
            && let Some(text) = style_value(attribute, shared)
        {
            edits.push((declaration.text.clone(), text));
            value = shared;
        }
        for (index, stated) in values {
            match stated {
                Some(stated) if same(attribute, stated, value) => {
                    removed.entry(index).or_default().insert(attribute);
                }
                Some(_) => {}
                None => added.entry(index).or_default().push(format!(
                    " {attribute}={}",
                    reset(attribute).unwrap_or_default()
                )),
            }
        }
    }
    for (index, ranges) in dropped {
        let Some(rule) = rules.get(index) else {
            continue;
        };
        if ranges.len() == rule.declarations.len() {
            // The rule goes with its last declaration, and the gap before it.
            edits.retain(|(range, _)| !rule.whole.contains(&range.start));
            edits.push((from_line_start(styles, rule.whole.clone()), String::new()));
        } else {
            let lines = ranges
                .into_iter()
                .map(|range| from_line_start(styles, range));
            edits.extend(lines.map(|range| (range, String::new())));
        }
    }
    Ok((
        restyled(source, &tags, &removed, &added),
        edited(styles, edits),
    ))
}

/// The range with the white space before it, up to and with its line break. A
/// text that starts with the range loses the line break after it instead.
fn from_line_start(text: &str, range: Range<usize>) -> Range<usize> {
    let before = text.get(..range.start).unwrap_or_default();
    let start = before.trim_end().len();
    if start > 0 {
        return start..range.end;
    }
    let after = text.get(range.end..).unwrap_or_default();
    0..range.end + after.len() - after.trim_start().len()
}

/// The source with attributes taken out of and put into its tags.
fn restyled(
    source: &str,
    tags: &[Tag],
    removed: &BTreeMap<usize, BTreeSet<&str>>,
    added: &BTreeMap<usize, Vec<String>>,
) -> String {
    let mut edits = Vec::new();
    for (index, tag) in tags.iter().enumerate() {
        for attribute in removed.get(&index).into_iter().flatten() {
            if let Some(span) = tag.layout.attrs.get(*attribute) {
                edits.push((
                    tag.open.start + span.whole.start..tag.open.start + span.whole.end,
                    String::new(),
                ));
            }
        }
        if let Some(added) = added.get(&index) {
            let at = tag.open.start + tag.layout.insert_at;
            edits.push((at..at, added.concat()));
        }
    }
    edited(source, edits)
}

fn edited(text: &str, mut edits: Vec<(Range<usize>, String)>) -> String {
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    let mut result = String::with_capacity(text.len());
    let mut copied = 0;
    for (range, replacement) in edits {
        result.push_str(text.get(copied..range.start).unwrap_or_default());
        result.push_str(&replacement);
        copied = range.end;
    }
    result.push_str(text.get(copied..).unwrap_or_default());
    result
}

/// Give a source without a stylesheet one, as a joined text: a rule per layer
/// name, with what all layers of that name state and at least half of them
/// state alike. Names with the same rule share it. `None` when there is
/// nothing to put in it.
pub fn derive(source: &str, file: &str) -> Result<Option<String>, FnxError> {
    derive_from(source, "", file)
}

/// [`derive`], starting from the stylesheet the design has: its rules, order
/// and comments stay, and what they leave unsaid is added to them.
pub fn derive_from(source: &str, styles: &str, file: &str) -> Result<Option<String>, FnxError> {
    if tail_of(source).is_some() || imports_styles(source, file) {
        return Ok(None);
    }
    let existing = parse(styles)?;
    let mut additions: BTreeMap<usize, String> = BTreeMap::new();
    let tags = tags(source)?;
    let mut classes: Vec<(&str, Vec<&Tag>)> = Vec::new();
    let mut by_class: BTreeMap<&str, usize> = BTreeMap::new();
    for tag in &tags {
        if let Some(class) = tag.class.as_deref() {
            let index = *by_class.entry(class).or_insert_with(|| {
                classes.push((class, Vec::new()));
                classes.len() - 1
            });
            if let Some((_, tags)) = classes.get_mut(index) {
                tags.push(tag);
            }
        }
    }
    let mut rules: Vec<(Vec<&str>, String)> = Vec::new();
    for (class, tags) in classes {
        let mut body = String::new();
        let ruled: BTreeSet<&str> = tags
            .iter()
            .flat_map(|tag| reaching(tag, &existing).into_keys())
            .collect();
        for (property, attribute) in PROPERTIES {
            if ruled.contains(attribute) {
                continue;
            }
            let values: Vec<&str> = tags
                .iter()
                .filter(|tag| tag.takes(property, attribute))
                .filter_map(|tag| tag.value(source, attribute))
                .collect();
            if values.len() != tags.len() {
                continue;
            }
            let count = |value: &str| {
                values
                    .iter()
                    .filter(|other| same(attribute, other, value))
                    .count()
            };
            // The first of the most common, so the result does not depend on chance.
            let Some(value) = values.iter().rev().max_by_key(|value| count(value)) else {
                continue;
            };
            if count(value) * 2 >= values.len()
                && (count(value) > 1 || values.len() == 1)
                && let Some(text) = style_value(attribute, value)
            {
                body.push_str(&format!("  {property}: {text};\n"));
            }
        }
        if body.is_empty() {
            continue;
        }
        if let Some(index) = existing.iter().rposition(|rule| rule.classes == [class]) {
            additions.insert(index, body);
            continue;
        }
        match rules.iter_mut().find(|(_, other)| *other == body) {
            Some((classes, _)) => classes.push(class),
            None => rules.push((vec![class], body)),
        }
    }
    if rules.is_empty() && existing.is_empty() {
        return Ok(None);
    }
    let mut kept = edited(
        styles,
        additions
            .into_iter()
            .filter_map(|(index, body)| Some(added_to(styles, existing.get(index)?, &body)))
            .collect(),
    );
    if !kept.is_empty() && !rules.is_empty() {
        kept.truncate(kept.trim_end().len());
        kept.push_str("\n\n");
    }
    let fresh = rules
        .iter()
        .map(|(classes, body)| {
            let selector = classes
                .iter()
                .map(|class| format!(".{class}"))
                .collect::<Vec<_>>();
            format!("{} {{\n{body}}}\n", selector.join(", "))
        })
        .collect::<Vec<_>>()
        .join("\n");
    let styles = kept + &fresh;
    let mut seen = false;
    let mut imported = String::with_capacity(source.len() + 32);
    for line in source.split_inclusive('\n') {
        imported.push_str(line);
        if !seen && line.trim_start().starts_with("import ") {
            imported.push_str(&import_line(file));
            imported.push('\n');
            seen = true;
        }
    }
    if !seen {
        imported = format!("{}\n{source}", import_line(file));
    }
    Ok(Some(with_tail(imported, &styles)))
}

/// The edit that puts more declarations, one per line, into a rule.
fn added_to(styles: &str, rule: &Rule, body: &str) -> (Range<usize>, String) {
    let text = styles.get(rule.whole.clone()).unwrap_or_default();
    let open = text.trim_end_matches('}').trim_end();
    let at = rule.whole.start + open.len();
    let between = if text.contains('\n') { "\n  " } else { " " };
    let mut added = String::new();
    if !open.ends_with([';', '{', '/']) {
        added.push(';');
    }
    for line in body.lines() {
        added.push_str(between);
        added.push_str(line.trim());
    }
    (at..at, added)
}

/// The classes of a stylesheet that no layer has, each with its offset.
pub fn unused_classes(source: &str, styles: &str) -> Result<Vec<(String, usize)>, FnxError> {
    let used: BTreeSet<String> = tags(source)?
        .into_iter()
        .filter_map(|tag| tag.class)
        .collect();
    Ok(parse(styles)?
        .into_iter()
        .flat_map(|rule| {
            let start = rule.whole.start;
            rule.classes.into_iter().map(move |class| (class, start))
        })
        .filter(|(class, _)| !used.contains(class))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "page.fss";
    const SOURCE: &str = r##"import { Frame, Rect, Text } from "../../fnx";
import "./page.fss";
export default function Team() {
  return (
    <Frame name="Team" width={390} height={844}>
      <Frame name="Member row">
        <Rect name="Avatar" width={40} height={40} />
        <Text name="Person" content="Ana" />
      </Frame>
      <Frame name="Member row" gap={16}>
        <Text name="Person" content="Bo" color="#FF0000" />
      </Frame>
    </Frame>
  );
}
"##;
    const STYLES: &str = "/* The list */
.team { layout: column; padding: 24 16; background: $Theme/surface #FFFFFF; }
.member-row {
  layout: row;
  gap: 12;
  border-bottom: 1 #E5E7EB;
}
.avatar { fill: #E5E7EB; border-radius: 20 }
.person, .role { font-size: 14; color: #111827; font-family: Source Sans Pro; }
";

    fn joined() -> String {
        join(SOURCE, STYLES).expect("join")
    }

    #[test]
    fn a_rule_styles_every_layer_of_its_name_and_the_tag_wins() {
        let joined = joined();
        assert!(joined.contains(
            r##"<Frame name="Team" width={390} height={844} background="$Theme/surface #FFFFFF" layout="column" padding={[24, 16]}>"##
        ), "{joined}");
        assert!(joined.contains(
            r##"<Frame name="Member row" gap={16} border_bottom="1 #E5E7EB" layout="row">"##
        ));
        assert!(joined.contains(r##"fill="#E5E7EB""##) && joined.contains("corner_radius={20}"));
        assert!(joined.contains(
            r##"content="Bo" color="#FF0000" font_family="Source Sans Pro" font_size={14} />"##
        ));
        // The lines of the source keep their numbers, so errors point at them.
        for (line, text) in SOURCE.lines().enumerate() {
            assert!(joined.lines().nth(line).is_some_and(|joined| {
                joined
                    .trim_start()
                    .starts_with(text.trim_start().trim_end_matches(['>', '/', ' ']))
            }));
        }
        assert_eq!(
            split(&joined, FILE).expect("split"),
            Some((SOURCE.to_owned(), STYLES.to_owned())),
            "nothing changed, so neither file does"
        );
    }

    fn after(from: &str, to: &str) -> (String, String) {
        let joined = joined();
        assert!(joined.contains(from), "{joined}");
        let edited = joined.replacen(from, to, 1);
        let parts = split(&edited, FILE).expect("split").expect("styles");
        let again = join(&parts.0, &parts.1).expect("join again");
        assert_eq!(
            crate::parse_doc(tail_of(&again).expect("tail").0).expect("again"),
            crate::parse_doc(tail_of(&edited).expect("tail").0).expect("edited"),
        );
        parts
    }

    #[test]
    fn an_edit_of_one_layer_stays_with_it_and_an_edit_of_all_changes_the_rule() {
        let (source, styles) = after("font_size={14}", "font_size={18}");
        assert_eq!(styles, STYLES);
        assert!(
            source.contains(r##"content="Ana" font_size={18} />"##),
            "{source}"
        );

        let (source, styles) = after("corner_radius={20}", "corner_radius={8.0}");
        assert!(styles.contains("border-radius: 8.0 }"), "{styles}");
        assert_eq!(source, SOURCE);

        // A value taken off one layer is said on it; the others keep the rule.
        let (source, styles) = after(r##" border_bottom="1 #E5E7EB""##, "");
        assert!(!styles.contains("border-bottom"), "{styles}");
        assert!(
            source.contains(r##"gap={16} border_bottom="1 #E5E7EB">"##),
            "{source}"
        );
        let (source, styles) = after(r##" color="#111827""##, "");
        assert!(!styles.contains("color: #111827"), "{styles}\n{source}");
        let (source, styles) = after(" font_size={14}", "");
        assert_eq!(styles, STYLES);
        assert!(
            source.contains(r##"content="Ana" font_size={16} />"##),
            "{source}"
        );

        // Renaming a layer takes it out of the rule with its styles on it.
        let (source, styles) = after(r##"name="Avatar""##, r##"name="Photo""##);
        assert_eq!(styles, STYLES);
        assert!(source.contains(r##"fill="#E5E7EB""##), "{source}");
    }

    #[test]
    fn a_fresh_stylesheet_holds_what_layers_of_one_name_share() {
        let plain = tail_of(&joined())
            .map(|(source, _)| without_import(source, FILE))
            .expect("tail");
        let derived = derive(&plain, FILE).expect("derive").expect("styles");
        let (source, styles) = split(&derived, FILE).expect("split").expect("parts");
        assert!(source.contains(r##"<Frame name="Team">"##), "{source}");
        assert!(
            source.contains(r##"<Text name="Person" content="Ana" color="#111827" />"##),
            "{source}"
        );
        assert!(
            styles.contains(".member-row {\n  layout: row;\n  border-bottom: 1 #E5E7EB;\n}"),
            "{styles}"
        );
        assert!(source.contains("import \"./page.fss\";"));
        assert_eq!(derive(&derived, FILE).expect("derive"), None, "it has one");
        assert_eq!(without_styles(&derived, FILE), plain);
    }

    #[test]
    fn a_reprinted_source_keeps_the_stylesheet_it_had() {
        let plain = tail_of(&joined())
            .map(|(source, _)| without_import(source, FILE))
            .expect("tail")
            .replace(
                "<Rect name=\"Avatar\"",
                "<Rect name=\"Avatar\" width={40} height={40}",
            )
            .replacen(
                " width={40} height={40} width={40} height={40}",
                " width={40} height={40}",
                1,
            )
            .replace(
                "<Text name=\"Person\"",
                "<Text name=\"Person\" font_weight={600}",
            )
            .replace(
                "    </Frame>\n  );",
                "      <Text name=\"Note\" color=\"#FF0000\" />\n    </Frame>\n  );",
            );
        let joined = derive_from(&plain, STYLES, FILE)
            .expect("derive")
            .expect("styles");
        let (source, styles) = split(&joined, FILE).expect("split").expect("parts");
        assert!(styles.starts_with("/* The list */\n.team {"), "{styles}");
        assert!(
            styles.contains("border-radius: 20; width: 40; height: 40; }"),
            "{styles}"
        );
        assert!(styles.contains("color: #111827; font-family: Source Sans Pro; }\n\n.person {\n  font-weight: 600;\n}\n"), "{styles}");
        assert!(
            styles.ends_with(".note {\n  color: #FF0000;\n}\n"),
            "{styles}"
        );
        assert!(source.contains("<Rect name=\"Avatar\" />"), "{source}");
        assert!(source.contains("gap={16}"), "{source}");
    }

    #[test]
    fn every_sample_design_reads_back_from_its_two_files() {
        fn files(folder: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(folder).expect("folder").flatten() {
                let path = entry.path();
                if path.is_dir() {
                    files(&path, found);
                } else if path.extension().is_some_and(|extension| extension == "fnx") {
                    found.push(path);
                }
            }
        }
        let mut found = Vec::new();
        let samples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/samples");
        files(&samples, &mut found);
        assert!(found.len() > 20);
        for file in found {
            let source = std::fs::read_to_string(&file).expect("sample");
            let text = crate::print_doc("P", &crate::parse_doc(&source).expect("parse"));
            let Some(joined) = derive(&text, FILE).expect("derive") else {
                continue;
            };
            let (source, styles) = split(&joined, FILE)
                .expect("split")
                .unwrap_or_else(|| panic!("{}", file.display()));
            let again = join(&source, &styles).expect("join");
            assert_eq!(
                split(&again, FILE).expect("split"),
                Some((source, styles)),
                "{}",
                file.display()
            );
            assert_eq!(
                crate::parse_doc(&again).expect("again"),
                crate::parse_doc(&text).expect("text"),
                "{}",
                file.display()
            );
        }
    }

    #[test]
    fn a_problem_in_a_stylesheet_names_its_place() {
        for (styles, position, words) in [
            (".a { gap: 4 ", (1, 11), "not closed"),
            (".a {\n  gapp: 4;\n}", (2, 3), "no property `gapp`"),
            (".a:hover { gap: 4; }", (1, 3), "not supported yet"),
            ("a { }", (1, 1), "name of a layer"),
            (".a { gap: 4; gap: 5; }", (1, 14), "twice"),
            (".a { padding: 1 2 3 4 5; }", (1, 15), "not a value"),
        ] {
            let error = check_styles(styles).expect_err(styles);
            assert_eq!(error.position(), Some(position), "{error}");
            assert!(error.to_string().contains(words), "{error}");
        }
        assert_eq!(
            unused_classes(SOURCE, STYLES).expect("classes"),
            vec![("role".to_owned(), STYLES.find(".person").expect("rule"))]
        );
    }
}
