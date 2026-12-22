#![allow(dead_code)] // test/simulator accessors are compiled conditionally
//! Neo-Riemannian Tonnetz explorer.
//!
//! A 3×4 fundamental cell tiling of the 24 major/minor triads, with the three
//! classic voice-leading transformations: P (parallel), L (leading-tone
//! exchange), and R (relative).

use std::sync::{Arc, Mutex};

use gpui::{
    canvas, div, point, prelude::*, px, rgb, Bounds, Context, FontWeight, MouseButton, PathBuilder,
    Pixels, Window,
};

use crate::audio;
use crate::chord_builder::voiced_midi;
use crate::exercise::{action_button, page_header, section_label};
use crate::midi::MidiEvent;
use crate::theme;
use crate::theory::{self, Key};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriadQuality {
    Major,
    Minor,
}

impl TriadQuality {
    pub fn label(self) -> &'static str {
        match self {
            TriadQuality::Major => "Major",
            TriadQuality::Minor => "Minor",
        }
    }

    pub fn intervals(self) -> &'static [u8] {
        match self {
            TriadQuality::Major => &[0, 4, 7],
            TriadQuality::Minor => &[0, 3, 7],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Triad {
    pub root: u8,
    pub quality: TriadQuality,
}

impl Triad {
    pub fn new(root: u8, quality: TriadQuality) -> Self {
        Self {
            root: root % 12,
            quality,
        }
    }

    pub fn name(self) -> String {
        format!(
            "{}{}",
            Key::major(self.root).name(),
            match self.quality {
                TriadQuality::Major => "",
                TriadQuality::Minor => "m",
            }
        )
    }

    pub fn pcs(self) -> [u8; 3] {
        let intervals = self.quality.intervals();
        [
            self.root,
            (self.root + intervals[1]) % 12,
            (self.root + intervals[2]) % 12,
        ]
    }

    pub fn note_names(self) -> Vec<String> {
        let root_name = Key::major(self.root).name();
        let root_letter = theory::note_letter(&root_name).unwrap_or(0);
        self.quality
            .intervals()
            .iter()
            .enumerate()
            .map(|(index, interval)| {
                theory::spell_letter(
                    (root_letter + index as u8 * 2) % 7,
                    (self.root + *interval) % 12,
                )
            })
            .collect()
    }

    pub fn midi_notes(self) -> Vec<u8> {
        voiced_midi(self.root, self.quality.intervals(), 0)
    }

    pub fn transformed(self, transform: Transform) -> Self {
        let next = match (self.quality, transform) {
            (TriadQuality::Major, Transform::P) => (self.root, TriadQuality::Minor),
            (TriadQuality::Major, Transform::L) => ((self.root + 4) % 12, TriadQuality::Minor),
            (TriadQuality::Major, Transform::R) => ((self.root + 9) % 12, TriadQuality::Minor),
            (TriadQuality::Minor, Transform::P) => (self.root, TriadQuality::Major),
            (TriadQuality::Minor, Transform::L) => ((self.root + 8) % 12, TriadQuality::Major),
            (TriadQuality::Minor, Transform::R) => ((self.root + 3) % 12, TriadQuality::Major),
        };
        Self::new(next.0, next.1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transform {
    P,
    L,
    R,
}

impl Transform {
    pub const ALL: [Transform; 3] = [Transform::P, Transform::L, Transform::R];

    pub fn letter(self) -> &'static str {
        match self {
            Transform::P => "P",
            Transform::L => "L",
            Transform::R => "R",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Transform::P => "Parallel",
            Transform::L => "Leading-tone",
            Transform::R => "Relative",
        }
    }
}

/// All 24 major and minor triads in a 3×4 Tonnetz fundamental grid.
pub fn lattice_triads() -> Vec<Triad> {
    let mut out = Vec::with_capacity(24);
    for j in 0..4u8 {
        for i in 0..3u8 {
            let root = (4 * i + 3 * j) % 12;
            out.push(Triad::new(root, TriadQuality::Major));
            out.push(Triad::new(root, TriadQuality::Minor));
        }
    }
    out
}

pub struct TonnetzTrainer {
    current: Triad,
    history: Vec<Triad>,
    moves: usize,
    /// Last painted chart bounds, used to turn window mouse coordinates into
    /// chart-local hit tests for clicking whole triangles.
    chart_bounds: Arc<Mutex<Bounds<Pixels>>>,
}

impl TonnetzTrainer {
    pub fn new() -> Self {
        let current = Triad::new(
            rand::random_range(0..12),
            if rand::random_range(0..2) == 0 {
                TriadQuality::Major
            } else {
                TriadQuality::Minor
            },
        );
        Self {
            current,
            history: vec![current],
            moves: 0,
            chart_bounds: Arc::new(Mutex::new(Bounds::default())),
        }
    }

    fn play_current(&self) {
        audio::play_chord(&self.current.midi_notes());
    }

    fn record(&mut self, next: Triad) {
        if next == self.current {
            return;
        }
        self.current = next;
        self.moves += 1;
        self.history.push(next);
        if self.history.len() > 24 {
            self.history.remove(0);
        }
    }

    /// Called when the module becomes active.
    pub fn activate(&mut self, _cx: &mut Context<Self>) {
        self.play_current();
    }

    pub fn apply_transform(&mut self, transform: Transform, cx: &mut Context<Self>) {
        let next = self.current.transformed(transform);
        self.record(next);
        self.play_current();
        cx.notify();
    }

    pub fn select_triad(&mut self, triad: Triad, cx: &mut Context<Self>) {
        self.record(triad);
        self.play_current();
        cx.notify();
    }

    pub fn new_triad(&mut self, cx: &mut Context<Self>) {
        let mut next = self.current;
        while next == self.current {
            next = Triad::new(
                rand::random_range(0..12),
                if rand::random_range(0..2) == 0 {
                    TriadQuality::Major
                } else {
                    TriadQuality::Minor
                },
            );
        }
        self.record(next);
        self.play_current();
        cx.notify();
    }

    /// MIDI hardware events are accepted but don't mutate the explorer yet.
    pub fn handle_midi_event(&mut self, _event: MidiEvent, _cx: &mut Context<Self>) {}

    pub fn clear_held(&mut self, _cx: &mut Context<Self>) {}

    #[cfg(any(test, feature = "sim"))]
    pub fn current(&self) -> Triad {
        self.current
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn moves(&self) -> usize {
        self.moves
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn set_triad(&mut self, triad: Triad) {
        self.current = triad;
        self.history = vec![triad];
        self.moves = 0;
    }
}

// ---- Lattice geometry ----

const CELL_W: f32 = 118.0;
const CELL_H: f32 = 102.2;
const LATTICE_W: f32 = 820.0;
const LATTICE_H: f32 = 445.0;
const X_OFFSET: f32 = 59.0;
const Y_OFFSET: f32 = 20.0;

fn vertex_pc(i: i32, j: i32) -> u8 {
    (4 * i + 3 * j).rem_euclid(12) as u8
}

fn vertex_pos(i: i32, j: i32) -> (f32, f32) {
    (
        X_OFFSET + i as f32 * CELL_W - 0.5 * j as f32 * CELL_W,
        Y_OFFSET + j as f32 * CELL_H,
    )
}

#[derive(Clone, Copy)]
struct LatticeTriangle {
    triad: Triad,
    cell: (i32, i32),
    vertices: [(f32, f32); 3],
    center: (f32, f32),
}

fn pc_name(pc: u8) -> String {
    Key::major(pc).name()
}

/// Repeated triangular tiling clipped to the 820×445 chart, so the lattice
/// fills the whole card while still cycling through all 24 triads.
fn lattice_triangles() -> Vec<LatticeTriangle> {
    let mut out = Vec::new();
    for j in -1..=4i32 {
        for i in -3..=9i32 {
            let root = vertex_pc(i, j);
            let major = Triad::new(root, TriadQuality::Major);
            push_visible_triangle(
                &mut out,
                major,
                (i, j),
                triangle_vertices_for(i, j, TriadQuality::Major),
            );
            let minor = Triad::new(root, TriadQuality::Minor);
            push_visible_triangle(
                &mut out,
                minor,
                (i, j),
                triangle_vertices_for(i, j, TriadQuality::Minor),
            );
        }
    }
    out
}

fn triangle_vertices_for(i: i32, j: i32, quality: TriadQuality) -> [(f32, f32); 3] {
    match quality {
        TriadQuality::Major => [
            vertex_pos(i, j),
            vertex_pos(i + 1, j),
            vertex_pos(i + 1, j + 1),
        ],
        TriadQuality::Minor => [
            vertex_pos(i, j),
            vertex_pos(i, j + 1),
            vertex_pos(i + 1, j + 1),
        ],
    }
}

fn neighbor_triangle(
    cell: (i32, i32),
    quality: TriadQuality,
    transform: Transform,
) -> (i32, i32, TriadQuality) {
    let (i, j) = cell;
    match (quality, transform) {
        (TriadQuality::Major, Transform::P) => (i, j, TriadQuality::Minor),
        (TriadQuality::Major, Transform::L) => (i + 1, j, TriadQuality::Minor),
        (TriadQuality::Major, Transform::R) => (i, j - 1, TriadQuality::Minor),
        (TriadQuality::Minor, Transform::P) => (i, j, TriadQuality::Major),
        (TriadQuality::Minor, Transform::L) => (i - 1, j, TriadQuality::Major),
        (TriadQuality::Minor, Transform::R) => (i, j + 1, TriadQuality::Major),
    }
}

fn transform_color(transform: Transform) -> u32 {
    match transform {
        Transform::P => theme::TONNETZ_P,
        Transform::L => theme::TONNETZ_L,
        Transform::R => theme::TONNETZ_R,
    }
}

#[derive(Clone, Copy)]
struct TransformEdge {
    transform: Transform,
    edge: [(f32, f32); 2],
    mid: (f32, f32),
}

fn push_visible_triangle(
    out: &mut Vec<LatticeTriangle>,
    triad: Triad,
    cell: (i32, i32),
    vertices: [(f32, f32); 3],
) {
    let min_x = vertices.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let max_x = vertices
        .iter()
        .map(|p| p.0)
        .fold(f32::NEG_INFINITY, f32::max);
    let min_y = vertices.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let max_y = vertices
        .iter()
        .map(|p| p.1)
        .fold(f32::NEG_INFINITY, f32::max);
    if max_x <= 0.0 || min_x >= LATTICE_W || max_y <= 0.0 || min_y >= LATTICE_H {
        return;
    }
    let center = (
        (vertices[0].0 + vertices[1].0 + vertices[2].0) / 3.0,
        (vertices[0].1 + vertices[1].1 + vertices[2].1) / 3.0,
    );
    out.push(LatticeTriangle {
        triad,
        cell,
        vertices,
        center,
    });
}

fn chip_fits(center: (f32, f32)) -> bool {
    center.0 >= 32.0
        && center.0 <= LATTICE_W - 32.0
        && center.1 >= 15.0
        && center.1 <= LATTICE_H - 15.0
}

fn center_distance(center: (f32, f32)) -> f32 {
    let dx = center.0 - LATTICE_W / 2.0;
    let dy = center.1 - LATTICE_H / 2.0;
    dx * dx + dy * dy
}

fn point_in_triangle(p: (f32, f32), vertices: [(f32, f32); 3]) -> bool {
    fn cross(a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
        (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
    }
    let d1 = cross(vertices[0], vertices[1], p);
    let d2 = cross(vertices[1], vertices[2], p);
    let d3 = cross(vertices[2], vertices[0], p);
    let has_neg = d1 < -0.01 || d2 < -0.01 || d3 < -0.01;
    let has_pos = d1 > 0.01 || d2 > 0.01 || d3 > 0.01;
    !(has_neg && has_pos)
}

impl TonnetzTrainer {
    fn render_lattice(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let current = self.current;
        let selected_pcs = current.pcs();
        let triangles = lattice_triangles();
        let primary_index = triangles
            .iter()
            .enumerate()
            .filter(|(_, triangle)| triangle.triad == current)
            .min_by(|(_, a), (_, b)| {
                center_distance(a.center)
                    .partial_cmp(&center_distance(b.center))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(index, _)| index);
        let primary = primary_index.map(|index| triangles[index]);
        let transform_edges: Vec<TransformEdge> = primary
            .map(|triangle| {
                Transform::ALL
                    .into_iter()
                    .filter_map(|transform| {
                        let (ni, nj, nq) =
                            neighbor_triangle(triangle.cell, triangle.triad.quality, transform);
                        let neighbor = triangle_vertices_for(ni, nj, nq);
                        let shared: Vec<(f32, f32)> = triangle
                            .vertices
                            .iter()
                            .copied()
                            .filter(|p| {
                                neighbor
                                    .iter()
                                    .any(|q| (q.0 - p.0).abs() < 0.01 && (q.1 - p.1).abs() < 0.01)
                            })
                            .collect();
                        if shared.len() != 2 {
                            return None;
                        }
                        Some(TransformEdge {
                            transform,
                            edge: [shared[0], shared[1]],
                            mid: (
                                (shared[0].0 + shared[1].0) / 2.0,
                                (shared[0].1 + shared[1].1) / 2.0,
                            ),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let canvas_triangles = triangles.clone();
        let canvas_edges = transform_edges.clone();
        let click_triangles = triangles.clone();
        let click_edges = transform_edges.clone();
        let bounds_store = self.chart_bounds.clone();
        let canvas_bounds = self.chart_bounds.clone();
        let select_entity = entity.clone();

        let chart = div()
            .relative()
            .w(px(LATTICE_W))
            .h(px(LATTICE_H))
            .rounded_lg()
            .overflow_hidden()
            .bg(rgb(theme::BG))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                let origin = bounds_store
                    .lock()
                    .map(|bounds| bounds.origin)
                    .unwrap_or_default();
                let local = (
                    (event.position.x - origin.x).as_f32(),
                    (event.position.y - origin.y).as_f32(),
                );
                // Let the P/L/R edge badges own clicks near their centers.
                if click_edges.iter().any(|edge| {
                    let dx = local.0 - edge.mid.0;
                    let dy = local.1 - edge.mid.1;
                    dx * dx + dy * dy <= 13.0 * 13.0
                }) {
                    return;
                }
                if let Some(triangle) = click_triangles
                    .iter()
                    .find(|triangle| point_in_triangle(local, triangle.vertices))
                {
                    let triad = triangle.triad;
                    select_entity.update(cx, |trainer, cx| {
                        trainer.select_triad(triad, cx);
                    });
                }
            })
            .child(
                div().absolute().top_0().left_0().size_full().child(
                    canvas(
                        move |bounds, _, _| {
                            if let Ok(mut stored) = canvas_bounds.lock() {
                                *stored = bounds;
                            }
                            bounds
                        },
                        move |bounds, _, window, _| {
                            let ox = bounds.origin.x;
                            let oy = bounds.origin.y;
                            // Triangle fills.
                            for triangle in &canvas_triangles {
                                let selected = triangle.triad == current;
                                let color = match (triangle.triad.quality, selected) {
                                    (TriadQuality::Major, false) => theme::TONNETZ_MAJOR_FILL,
                                    (TriadQuality::Major, true) => theme::TONNETZ_MAJOR_SELECTED,
                                    (TriadQuality::Minor, false) => theme::TONNETZ_MINOR_FILL,
                                    (TriadQuality::Minor, true) => theme::TONNETZ_MINOR_SELECTED,
                                };
                                if let Some(path) = triangle_path(triangle, ox, oy) {
                                    window.paint_path(path, rgb(color));
                                }
                            }
                            // Edges.
                            for (index, triangle) in canvas_triangles.iter().enumerate() {
                                if Some(index) == primary_index {
                                    continue;
                                }
                                let color = if triangle.triad == current {
                                    match current.quality {
                                        TriadQuality::Major => theme::ACCENT_BRIGHT,
                                        TriadQuality::Minor => theme::TONNETZ_MINOR_TEXT,
                                    }
                                } else {
                                    theme::TONNETZ_EDGE
                                };
                                if let Some(path) = triangle_outline(triangle, ox, oy) {
                                    window.paint_path(path, rgb(color));
                                }
                            }
                            // P/L/R transformation edges on the primary copy.
                            for transform_edge in &canvas_edges {
                                let start = point(
                                    ox + px(transform_edge.edge[0].0),
                                    oy + px(transform_edge.edge[0].1),
                                );
                                let end = point(
                                    ox + px(transform_edge.edge[1].0),
                                    oy + px(transform_edge.edge[1].1),
                                );
                                let mut under = PathBuilder::stroke(px(4.5));
                                under.move_to(start);
                                under.line_to(end);
                                if let Ok(path) = under.build() {
                                    window.paint_path(path, rgb(theme::BG));
                                }
                                let mut stroke = PathBuilder::stroke(px(2.5));
                                stroke.move_to(start);
                                stroke.line_to(end);
                                if let Ok(path) = stroke.build() {
                                    window.paint_path(
                                        path,
                                        rgb(transform_color(transform_edge.transform)),
                                    );
                                }
                            }
                        },
                    )
                    .size_full(),
                ),
            )
            // Pitch-class vertices (repeated across the tiled lattice).
            .children(
                (-3..=10i32)
                    .flat_map(|i| (-1..=5i32).map(move |j| (i, j)))
                    .filter_map(move |(i, j)| {
                        let (x, y) = vertex_pos(i, j);
                        if x < 10.0 || x > LATTICE_W - 10.0 || y < 10.0 || y > LATTICE_H - 10.0 {
                            return None;
                        }
                        let pc = vertex_pc(i, j);
                        let on_triad = selected_pcs.contains(&pc);
                        let (bg, border, text) = if on_triad {
                            match current.quality {
                                TriadQuality::Major => {
                                    (theme::ACCENT_SOFT, theme::ACCENT, theme::ACCENT_BRIGHT)
                                }
                                TriadQuality::Minor => (
                                    theme::TONNETZ_MINOR_SOFT,
                                    theme::TONNETZ_MINOR_BORDER,
                                    theme::TONNETZ_MINOR_TEXT,
                                ),
                            }
                        } else {
                            (
                                theme::SURFACE_RAISED,
                                theme::BORDER_STRONG,
                                theme::TEXT_SECONDARY,
                            )
                        };
                        Some(
                            div()
                                .absolute()
                                .left(px(x - 11.0))
                                .top(px(y - 11.0))
                                .w(px(22.0))
                                .h(px(22.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(rgb(bg))
                                .border_1()
                                .border_color(rgb(border))
                                .text_size(px(9.0))
                                .font_weight(if on_triad {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(rgb(text))
                                .child(pc_name(pc)),
                        )
                    }),
            )
            // Triad names printed directly inside each triangle; the whole
            // triangle is the click target via the chart's mouse handler.
            .children(
                triangles
                    .iter()
                    .filter(move |triangle| chip_fits(triangle.center))
                    .map(move |triangle| {
                        let triad = triangle.triad;
                        let selected = triad == current;
                        let is_major = triad.quality == TriadQuality::Major;
                        let (text, weight) = if selected {
                            if is_major {
                                (theme::TEXT, FontWeight::SEMIBOLD)
                            } else {
                                (0xfff1c9, FontWeight::SEMIBOLD)
                            }
                        } else if is_major {
                            (theme::ACCENT_BRIGHT, FontWeight::MEDIUM)
                        } else {
                            (theme::TONNETZ_MINOR_TEXT, FontWeight::MEDIUM)
                        };
                        div()
                            .absolute()
                            .left(px(triangle.center.0 - 28.0))
                            .top(px(triangle.center.1 - 8.0))
                            .w(px(56.0))
                            .flex()
                            .justify_center()
                            .text_size(px(11.0))
                            .font_weight(weight)
                            .text_color(rgb(text))
                            .child(triad.name())
                    }),
            )
            // P / L / R badges on the current triangle's three edges.
            .children(
                transform_edges
                    .iter()
                    .enumerate()
                    .map(move |(index, edge)| {
                        let transform = edge.transform;
                        let color = transform_color(transform);
                        let click_entity = entity.clone();
                        let debug = format!("tonnetz-edge-{}", transform.label().to_lowercase());
                        div()
                            .id(("tonnetz-edge", index))
                            .debug_selector(move || debug.clone())
                            .absolute()
                            .left(px(edge.mid.0 - 9.0))
                            .top(px(edge.mid.1 - 9.0))
                            .w(px(18.0))
                            .h(px(18.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(rgb(theme::BG))
                            .border_1()
                            .border_color(rgb(color))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                            .active(|s| s.opacity(0.85))
                            .text_size(px(9.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(color))
                            .on_click(move |_, _, cx| {
                                click_entity.update(cx, |trainer, cx| {
                                    trainer.apply_transform(transform, cx)
                                });
                            })
                            .child(transform.letter())
                    }),
            );

        chart
    }

    pub fn render_content(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let current = self.current;
        let notes = current.note_names().join(" · ");
        let moves_label = if self.moves == 1 {
            "1 move".to_string()
        } else {
            format!("{} moves", self.moves)
        };

        let header = page_header(
            "Neo-Riemannian Tonnetz",
            "Explore the 24 major and minor triads through P, L, and R voice-leading moves.",
            moves_label,
            false,
        );

        let (quality_text, quality_bg, quality_border) = match current.quality {
            TriadQuality::Major => (theme::ACCENT_BRIGHT, theme::ACCENT_SOFT, theme::ACCENT),
            TriadQuality::Minor => (
                theme::TONNETZ_MINOR_TEXT,
                theme::TONNETZ_MINOR_SOFT,
                theme::TONNETZ_MINOR_BORDER,
            ),
        };
        let name_color = match current.quality {
            TriadQuality::Major => theme::TEXT,
            TriadQuality::Minor => theme::TONNETZ_MINOR_TEXT,
        };

        let current_card =
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_4()
                .p_4()
                .rounded_xl()
                .bg(rgb(theme::SURFACE))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .min_w(px(190.0))
                        .child(section_label("CURRENT TRIAD"))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_2xl()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(name_color))
                                        .child(current.name()),
                                )
                                .child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded_full()
                                        .bg(rgb(quality_bg))
                                        .border_1()
                                        .border_color(rgb(quality_border))
                                        .text_size(px(9.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(quality_text))
                                        .child(current.quality.label().to_uppercase()),
                                ),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme::ACCENT_BRIGHT))
                                .child(notes),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_stretch()
                        .gap_2()
                        .flex_1()
                        .min_w(px(0.0))
                        .children(Transform::ALL.into_iter().enumerate().map(
                            |(index, transform)| {
                                let target = current.transformed(transform);
                                let click_entity = entity.clone();
                                let debug = format!(
                                    "tonnetz-transform-{}",
                                    transform.label().to_lowercase()
                                );
                                div()
                                    .id(("tonnetz-transform", index))
                                    .debug_selector(move || debug.clone())
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .p_2()
                                    .rounded_lg()
                                    .bg(rgb(theme::SURFACE_RAISED))
                                    .border_1()
                                    .border_color(rgb(theme::BORDER))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                                    .active(|s| s.opacity(0.9))
                                    .on_click(move |_, _, cx| {
                                        click_entity.update(cx, |trainer, cx| {
                                            trainer.apply_transform(transform, cx)
                                        });
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .w(px(18.0))
                                                    .h(px(18.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded_sm()
                                                    .border_1()
                                                    .border_color(rgb(theme::ACCENT))
                                                    .bg(rgb(theme::ACCENT_SOFT))
                                                    .text_size(px(9.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(theme::ACCENT_BRIGHT))
                                                    .child(transform.letter()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                                    .child(transform.label()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(16.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::TEXT))
                                            .child(target.name()),
                                    )
                            },
                        )),
                );

        let new_entity = entity.clone();
        let history_len = self.history.len();
        let history_start = history_len.saturating_sub(8);
        let history_items =
            self.history[history_start..]
                .iter()
                .enumerate()
                .map(|(offset, triad)| {
                    let triad = *triad;
                    let index = history_start + offset;
                    let selected = triad == current;
                    let click_entity = entity.clone();
                    let is_last = index + 1 == history_len;
                    let debug = format!("tonnetz-history-{index}");
                    let (text, bg, border) = if selected {
                        (theme::ACCENT_BRIGHT, theme::ACCENT_SOFT, theme::ACCENT)
                    } else {
                        (theme::TEXT_SECONDARY, theme::SURFACE_RAISED, theme::BORDER)
                    };
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .id(("tonnetz-history", index))
                                .debug_selector(move || debug.clone())
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded_sm()
                                .bg(rgb(bg))
                                .border_1()
                                .border_color(rgb(border))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                                .active(|s| s.opacity(0.85))
                                .text_size(px(10.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(text))
                                .on_click(move |_, _, cx| {
                                    click_entity
                                        .update(cx, |trainer, cx| trainer.select_triad(triad, cx));
                                })
                                .child(triad.name()),
                        )
                        .when(!is_last, |this| {
                            this.child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(theme::TEXT_FAINT))
                                    .child("→"),
                            )
                        })
                });

        let lattice_card = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_xl()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(section_label("TONNETZ · 24 TRIADS"))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child("Click a triangle · P L R transform"),
                            )
                            .child(action_button(
                                "tonnetz-new",
                                "↻ New triad",
                                "N",
                                false,
                                move |_, _, cx| {
                                    new_entity.update(cx, |trainer, cx| trainer.new_triad(cx));
                                },
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_center()
                    .w_full()
                    .child(self.render_lattice(cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(section_label("PATH"))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .flex_wrap()
                            .gap_1()
                            .children(history_items),
                    ),
            );

        div()
            .flex()
            .flex_col()
            .gap_4()
            .size_full()
            .px(px(24.0))
            .pb(px(24.0))
            .pt(px(14.0))
            .child(header)
            .child(current_card)
            .child(lattice_card)
    }
}

fn triangle_path(
    triangle: &LatticeTriangle,
    ox: gpui::Pixels,
    oy: gpui::Pixels,
) -> Option<gpui::Path> {
    let mut builder = PathBuilder::fill();
    builder.move_to(point(
        ox + px(triangle.vertices[0].0),
        oy + px(triangle.vertices[0].1),
    ));
    builder.line_to(point(
        ox + px(triangle.vertices[1].0),
        oy + px(triangle.vertices[1].1),
    ));
    builder.line_to(point(
        ox + px(triangle.vertices[2].0),
        oy + px(triangle.vertices[2].1),
    ));
    builder.close();
    builder.build().ok()
}

fn triangle_outline(
    triangle: &LatticeTriangle,
    ox: gpui::Pixels,
    oy: gpui::Pixels,
) -> Option<gpui::Path> {
    let mut builder = PathBuilder::stroke(px(1.25));
    builder.move_to(point(
        ox + px(triangle.vertices[0].0),
        oy + px(triangle.vertices[0].1),
    ));
    builder.line_to(point(
        ox + px(triangle.vertices[1].0),
        oy + px(triangle.vertices[1].1),
    ));
    builder.line_to(point(
        ox + px(triangle.vertices[2].0),
        oy + px(triangle.vertices[2].1),
    ));
    builder.close();
    builder.build().ok()
}

impl gpui::Render for TonnetzTrainer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_content(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn transformations_match_neo_riemannian_definitions() {
        let c = Triad::new(0, TriadQuality::Major);
        assert_eq!(
            c.transformed(Transform::P),
            Triad::new(0, TriadQuality::Minor)
        );
        assert_eq!(
            c.transformed(Transform::L),
            Triad::new(4, TriadQuality::Minor)
        );
        assert_eq!(
            c.transformed(Transform::R),
            Triad::new(9, TriadQuality::Minor)
        );
        assert_eq!(c.transformed(Transform::P).name(), "Cm");
        assert_eq!(c.transformed(Transform::L).name(), "Em");
        assert_eq!(c.transformed(Transform::R).name(), "Am");

        let a_minor = Triad::new(9, TriadQuality::Minor);
        assert_eq!(a_minor.transformed(Transform::R), c);
        assert_eq!(
            a_minor.transformed(Transform::L),
            Triad::new(5, TriadQuality::Major)
        );
        assert_eq!(
            a_minor.transformed(Transform::P),
            Triad::new(9, TriadQuality::Major)
        );
    }

    #[test]
    fn every_transform_changes_one_note_and_is_an_involution() {
        for triad in lattice_triads() {
            let pcs: BTreeSet<u8> = triad.pcs().into_iter().collect();
            for transform in Transform::ALL {
                let next = triad.transformed(transform);
                let next_pcs: BTreeSet<u8> = next.pcs().into_iter().collect();
                assert_eq!(pcs.intersection(&next_pcs).count(), 2);
                assert_eq!(next.transformed(transform), triad);
            }
        }
    }

    #[test]
    fn lattice_covers_all_24_triads_once() {
        let triads = lattice_triads();
        assert_eq!(triads.len(), 24);
        let unique: BTreeSet<(u8, bool)> = triads
            .iter()
            .map(|triad| (triad.root, triad.quality == TriadQuality::Major))
            .collect();
        assert_eq!(unique.len(), 24);
    }

    #[test]
    fn point_in_triangle_checks_interior() {
        let triangle = [(0.0, 0.0), (100.0, 0.0), (50.0, 80.0)];
        assert!(point_in_triangle((50.0, 20.0), triangle));
        assert!(point_in_triangle((50.0, 0.0), triangle));
        assert!(!point_in_triangle((10.0, 70.0), triangle));
        assert!(!point_in_triangle((110.0, 10.0), triangle));
    }

    #[test]
    fn spells_triad_notes_diatonically() {
        assert_eq!(
            Triad::new(0, TriadQuality::Major).note_names(),
            ["C", "E", "G"]
        );
        assert_eq!(
            Triad::new(0, TriadQuality::Minor).note_names(),
            ["C", "Eb", "G"]
        );
        assert_eq!(
            Triad::new(9, TriadQuality::Minor).note_names(),
            ["A", "C", "E"]
        );
        assert_eq!(
            Triad::new(6, TriadQuality::Minor).note_names(),
            ["F#", "A", "C#"]
        );
        assert_eq!(
            Triad::new(10, TriadQuality::Major).note_names(),
            ["Bb", "D", "F"]
        );
    }
}
