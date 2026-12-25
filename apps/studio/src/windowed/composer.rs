use std::{collections::HashMap, ops::Range, sync::Arc};

use bevy::{
    ecs::system::SystemParam,
    prelude::*,
    text::{FontSource, LineBreak, LineHeight, RemSize},
    ui::{ComputedUiRenderTargetInfo, FocusPolicy},
};
use cosmic_text::{fontdb, Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Wrap};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub(super) struct Clipboard {
    fallback: Option<String>,
    platform: Option<arboard::Clipboard>,
}

impl Clipboard {
    pub(super) fn copy(&mut self, text: &str) {
        self.fallback = Some(text.to_owned());
        if self.platform.is_none() {
            self.platform = arboard::Clipboard::new().ok();
        }
        if let Some(clipboard) = &mut self.platform {
            let _ = clipboard.set_text(text.to_owned());
        }
    }

    pub(super) fn paste(&mut self) -> Option<String> {
        if self.platform.is_none() {
            self.platform = arboard::Clipboard::new().ok();
        }
        self.platform
            .as_mut()
            .and_then(|clipboard| clipboard.get_text().ok())
            .or_else(|| self.fallback.clone())
    }
}

#[derive(Clone, Default, PartialEq)]
struct Draft {
    text: String,
    caret: usize,
    anchor: usize,
    row_end: bool,
}

#[derive(Default)]
pub(super) struct Composer {
    draft: Draft,
    history: Vec<String>,
    history_index: Option<usize>,
    unsent: Option<Draft>,
    vertical_x: Option<f32>,
}

impl From<&str> for Composer {
    fn from(text: &str) -> Self {
        let mut composer = Self::default();
        composer.insert(text);
        composer
    }
}

impl Composer {
    pub(super) fn text(&self) -> &str {
        &self.draft.text
    }

    fn selection(&self) -> Range<usize> {
        self.draft.caret.min(self.draft.anchor)..self.draft.caret.max(self.draft.anchor)
    }

    pub(super) fn selected_text(&self) -> Option<&str> {
        let range = self.selection();
        (!range.is_empty()).then(|| &self.text()[range])
    }

    pub(super) fn insert(&mut self, text: &str) {
        let range = self.selection();
        let end = range.start + text.len();
        self.draft.text.replace_range(range, text);
        // Insertion/deletion can join two clusters (e.g. inserting a combining
        // mark or removing a separator). Keep the caret on a valid boundary.
        let end = boundaries(&self.draft.text)
            .find(|&index| index >= end)
            .unwrap_or(self.draft.text.len());
        self.move_to(end, false, true);
    }

    pub(super) fn delete(&mut self, right: bool) {
        if self.selection().is_empty() {
            self.horizontal(right, false, true);
        }
        self.insert("");
    }

    pub(super) fn select_all(&mut self) {
        self.draft.anchor = 0;
        self.move_to(self.text().len(), true, true);
    }

    fn move_to(&mut self, caret: usize, extend: bool, row_end: bool) {
        self.draft.caret = caret;
        self.draft.row_end = row_end;
        if !extend {
            self.draft.anchor = caret;
        }
        self.vertical_x = None;
    }

    pub(super) fn horizontal(&mut self, right: bool, word: bool, extend: bool) {
        let range = self.selection();
        let caret = if !extend && !range.is_empty() {
            if right {
                range.end
            } else {
                range.start
            }
        } else {
            let text = self.text();
            let at = self.draft.caret;
            if word {
                word_boundary(text, at, right)
            } else if right {
                boundaries(text).find(|&index| index > at).unwrap_or(at)
            } else {
                boundaries(text)
                    .take_while(|&index| index < at)
                    .last()
                    .unwrap_or(at)
            }
        };
        self.move_to(caret, extend, right);
    }

    pub(super) fn edge(&mut self, rows: &Rows, end: bool) {
        let row = &rows.0[rows.current(&self.draft)];
        self.move_to(if end { row.end } else { row.start }, false, end);
    }

    pub(super) fn vertical(&mut self, rows: &Rows, down: bool, extend: bool) {
        let index = rows.current(&self.draft);
        let target = if down {
            (index + 1 < rows.0.len()).then_some(index + 1)
        } else {
            index.checked_sub(1)
        };
        if let Some(target) = target {
            let x = self
                .vertical_x
                .unwrap_or_else(|| rows.0[index].x(self.draft.caret));
            let row = &rows.0[target];
            let next = row
                .stops
                .iter()
                .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
                .map_or(row.start, |&(index, _)| index);
            self.move_to(next, extend, next == row.end && row.start != row.end);
            self.vertical_x = Some(x);
        } else if !extend {
            self.recall(down);
        }
    }

    fn recall(&mut self, down: bool) {
        if self.history.is_empty() {
            return;
        }
        let index = match (down, self.history_index) {
            (true, None) => return,
            (true, Some(index)) if index + 1 == self.history.len() => {
                self.draft = self.unsent.take().unwrap_or_default();
                self.history_index = None;
                self.vertical_x = None;
                return;
            }
            (true, Some(index)) => index + 1,
            (false, Some(0)) => return,
            (false, Some(index)) => index - 1,
            (false, None) => {
                self.unsent = Some(self.draft.clone());
                self.history.len() - 1
            }
        };
        self.history_index = Some(index);
        self.draft.text.clone_from(&self.history[index]);
        self.move_to(self.text().len(), false, true);
    }

    pub(super) fn submitted(&mut self, sent: String) {
        if self.history.last() != Some(&sent) {
            self.history.push(sent);
        }
        self.draft = Draft::default();
        self.history_index = None;
        self.unsent = None;
        self.vertical_x = None;
    }
}

fn boundaries(text: &str) -> impl Iterator<Item = usize> + '_ {
    text.grapheme_indices(true)
        .map(|(index, _)| index)
        .chain(std::iter::once(text.len()))
}

// Match MAGE's word movement: identifiers are words, whitespace is skipped,
// and punctuation is crossed one cluster at a time.
fn word_boundary(text: &str, at: usize, right: bool) -> usize {
    fn step<'a>(
        clusters: impl Iterator<Item = (usize, &'a str)>,
        edge: impl Fn(usize, &str) -> usize,
        limit: usize,
    ) -> usize {
        let mut rest = clusters.skip_while(|(_, cluster)| cluster.trim().is_empty());
        let Some((index, cluster)) = rest.next() else {
            return limit;
        };
        let word = |s: &str| s.starts_with(|c: char| c.is_alphanumeric() || c == '_');
        let mut target = edge(index, cluster);
        if word(cluster) {
            for (index, cluster) in rest.take_while(|(_, cluster)| word(cluster)) {
                target = edge(index, cluster);
            }
        }
        target
    }
    if right {
        step(
            text[at..].grapheme_indices(true),
            |index, cluster| at + index + cluster.len(),
            text.len(),
        )
    } else {
        step(text[..at].grapheme_indices(true).rev(), |index, _| index, 0)
    }
}

#[derive(Debug)]
struct Row {
    start: usize,
    end: usize,
    stops: Vec<(usize, f32)>,
}

impl Row {
    fn x(&self, at: usize) -> f32 {
        self.stops
            .iter()
            .find(|&&(i, _)| i == at)
            .map_or(0.0, |&(_, x)| x)
    }
}

#[derive(Debug)]
pub(super) struct Rows(Vec<Row>);

impl Rows {
    fn current(&self, draft: &Draft) -> usize {
        let contains = |row: &Row| row.start <= draft.caret && draft.caret <= row.end;
        let row = if draft.row_end {
            self.0.iter().position(contains)
        } else {
            self.0.iter().rposition(contains)
        };
        row.unwrap_or(self.0.len() - 1)
    }

    fn new(text: &str, buffer: Option<&cosmic_text::Buffer>) -> Self {
        let mut start = 0;
        let mut rows = Vec::new();
        for (i, line) in text.split('\n').enumerate() {
            let end = start + line.len();
            let first = rows.len();
            if let Some(buffer) = buffer {
                for run in buffer.layout_runs().filter(|run| run.line_i == i) {
                    let mut stops = Vec::new();
                    for glyph in run.glyphs {
                        let Some(cluster) = line.get(glyph.start..glyph.end) else {
                            continue;
                        };
                        let count = cluster.graphemes(true).count().max(1) as f32;
                        for (n, offset) in boundaries(cluster).enumerate() {
                            let s = n as f32 / count;
                            let s = if glyph.level.is_rtl() { 1.0 - s } else { s };
                            stops.push((start + glyph.start + offset, glyph.x + glyph.w * s));
                        }
                    }
                    if !stops.is_empty() {
                        stops.sort_by_key(|&(index, _)| index);
                        stops.dedup_by_key(|point| point.0);
                        rows.push(Row {
                            start: stops[0].0,
                            end: stops.last().unwrap().0,
                            stops,
                        });
                    }
                }
            }
            if rows.len() == first {
                rows.push(Row {
                    start,
                    end,
                    stops: boundaries(line)
                        .enumerate()
                        .map(|(i, offset)| (start + offset, i as f32))
                        .collect(),
                });
            } else {
                // Space discarded at a wrap belongs to the previous row.
                // Preserve every caret boundary, even when it has no glyph.
                let mut next = end;
                for row in rows[first..].iter_mut().rev() {
                    let x = row.x(row.end);
                    row.stops.extend(
                        boundaries(text.get(row.end..next).unwrap_or(""))
                            .skip(1)
                            .map(|offset| (row.end + offset, x)),
                    );
                    row.end = row.end.max(next);
                    next = row.start;
                }
                let row = &mut rows[first];
                let x = row.x(row.start);
                row.stops.extend(
                    boundaries(&text[start..row.start])
                        .take_while(|&offset| start + offset < row.start)
                        .map(|offset| (start + offset, x)),
                );
                row.start = start;
            }
            start = end + 1;
        }
        Self(rows)
    }
}

#[derive(Component)]
pub(super) struct Field;

#[derive(SystemParam)]
pub(super) struct Layout<'w, 's> {
    field: Query<
        'w,
        's,
        (
            Entity,
            &'static ChildOf,
            &'static ComputedNode,
            &'static TextLayout,
            &'static TextFont,
            Option<&'static LineHeight>,
            &'static ComputedUiRenderTargetInfo,
        ),
        With<Field>,
    >,
    fonts: Option<Res<'w, Assets<Font>>>,
    rem_size: Option<Res<'w, RemSize>>,
    shaper: Local<'s, Shaper>,
}

// Bevy's Parley glyphs don't expose byte clusters. Keep a separate shaper
// for editing so click, caret, and selection continue to use UTF-8 offsets.
#[derive(Default)]
struct Shaper {
    fonts: Option<FontSystem>,
    faces: HashMap<AssetId<Font>, fontdb::ID>,
}

fn font_metrics(
    font: &TextFont,
    line_height: Option<&LineHeight>,
    target: &ComputedUiRenderTargetInfo,
    rem_size: RemSize,
) -> Metrics {
    let size = font.font_size.eval(target.logical_size(), rem_size);
    let height = match line_height.copied().unwrap_or_default() {
        LineHeight::Px(px) => px,
        LineHeight::RelativeToFont(ratio) => size * ratio,
    };
    Metrics::new(size, height)
}

impl Layout<'_, '_> {
    pub(super) fn rows(&mut self, text: &str) -> Rows {
        self.shape(text).unwrap_or_else(|| Rows::new(text, None))
    }

    fn shape(&mut self, text: &str) -> Option<Rows> {
        let (_, _, node, layout, font, line_height, target) = self.field.single().ok()?;
        let metrics = font_metrics(
            font,
            line_height,
            target,
            self.rem_size.as_deref().copied().unwrap_or_default(),
        )
        .scale(node.inverse_scale_factor().recip());
        let width = node.unrounded_size().x;
        if width <= 0.0 || metrics.font_size <= 0.0 || metrics.line_height <= 0.0 {
            return None;
        }
        let shaper = &mut *self.shaper;
        let font_system = shaper.fonts.get_or_insert_with(FontSystem::new);
        let asset_face = if let FontSource::Handle(handle) = &font.font {
            if let std::collections::hash_map::Entry::Vacant(face) = shaper.faces.entry(handle.id())
            {
                let asset = self.fonts.as_ref()?.get(handle)?;
                let ids = font_system
                    .db_mut()
                    .load_font_source(fontdb::Source::Binary(Arc::new(asset.data.clone())));
                face.insert(*ids.first()?);
            }
            let face = font_system.db().face(shaper.faces[&handle.id()])?;
            Some((
                face.families.first()?.0.clone(),
                face.stretch,
                face.style,
                face.weight,
            ))
        } else {
            None
        };
        let attrs = match (&font.font, &asset_face) {
            (_, Some((name, stretch, style, weight))) => Attrs::new()
                .family(Family::Name(name))
                .stretch(*stretch)
                .style(*style)
                .weight(*weight),
            (FontSource::Family(name), _) => Attrs::new().family(Family::Name(name)),
            _ => Attrs::new().family(Family::SansSerif),
        };
        let mut buffer = Buffer::new(font_system, metrics);
        buffer.set_size(font_system, Some(width), None);
        buffer.set_wrap(
            font_system,
            match layout.linebreak {
                LineBreak::WordBoundary => Wrap::Word,
                LineBreak::AnyCharacter => Wrap::Glyph,
                LineBreak::WordOrCharacter => Wrap::WordOrGlyph,
                LineBreak::NoWrap => Wrap::None,
            },
        );
        buffer.set_text(font_system, &display(text), attrs, Shaping::Advanced);
        Some(Rows::new(text, Some(&buffer)))
    }
}

pub(super) fn display(text: &str) -> String {
    // Keep a trailing empty paragraph in the rendered Text and in its height.
    if text.ends_with('\n') {
        format!("{text}\u{200b}")
    } else {
        text.into()
    }
}

pub(super) fn paint(
    mut commands: Commands,
    editor: Res<super::Editor>,
    style: Res<super::chat::Style>,
    mut layout: Layout,
    mut overlay: Local<Overlay>,
) {
    let Ok((_, layer, node, _, font, line_height, target)) = layout.field.single() else {
        return;
    };
    let layer = layer.parent();
    let scale = node.inverse_scale_factor();
    let size = node.unrounded_size();
    let line_height = font_metrics(
        font,
        line_height,
        target,
        layout.rem_size.as_deref().copied().unwrap_or_default(),
    )
    .line_height;
    let font = font.clone();
    let chat = editor.chat();
    let active = chat.chat_open && chat.chat_focus;
    let draft = &chat.command.draft;
    if overlay.state.as_ref().is_some_and(|state| {
        state.0 == active
            && state.1 == size
            && state.2 == scale
            && state.3.font == font.font
            && state.3.font_size == font.font_size
            && state.4 == style.palette.selected_bg
            && state.5 == style.palette.text
            && &state.6 == draft
    }) {
        return;
    }
    overlay.state = Some((
        active,
        size,
        scale,
        font.clone(),
        style.palette.selected_bg,
        style.palette.text,
        draft.clone(),
    ));
    for entity in overlay.marks.drain(..) {
        commands.entity(entity).despawn();
    }
    if !active || draft.text.is_empty() {
        return;
    }
    let Some(rows) = layout.shape(&draft.text) else {
        overlay.state = None;
        return;
    };
    let mut mark = |row: usize, x: f32, width: f32, rgb: u32, z: i32| {
        let entity = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Px(row as f32 * line_height),
                    left: Val::Px(x * scale),
                    width: Val::Px(width.max(1.0)),
                    height: Val::Px(line_height),
                    ..default()
                },
                FocusPolicy::Pass,
                BackgroundColor(super::chat::color(rgb)),
                ZIndex(z),
            ))
            .id();
        commands.entity(layer).add_child(entity);
        overlay.marks.push(entity);
    };
    let selection = chat.command.selection();
    if !selection.is_empty() {
        for (i, row) in rows.0.iter().enumerate() {
            let start = selection.start.max(row.start);
            let end = selection.end.min(row.end);
            let newline = selection.end > row.end
                && selection.start <= row.end
                && draft.text.as_bytes().get(row.end) == Some(&b'\n');
            if start < end || newline {
                let (x0, x1) = (row.x(start), row.x(end));
                mark(
                    i,
                    x0.min(x1),
                    (x0 - x1).abs() * scale + if newline { 4.0 } else { 0.0 },
                    style.palette.selected_bg,
                    -1,
                );
            }
        }
    }
    let row = rows.current(draft);
    mark(row, rows.0[row].x(draft.caret), 1.0, style.palette.text, 1);
}

#[derive(Default)]
pub(super) struct Overlay {
    state: Option<(bool, Vec2, f32, TextFont, u32, u32, Draft)>,
    marks: Vec<Entity>,
}
