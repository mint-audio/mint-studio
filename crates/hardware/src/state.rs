//! Format 1.1 mapping state (`docs/controller-mapping.md`, "Mapping state"): the focused deck, pad
//! modes and grid view offsets one mapping instance holds, and the paths that read or write it.

use crate::value::ControlValue;

/// The fixed pad mode names, in the contract's order.
pub const PAD_MODES: [&str; 7] = ["hotcue", "loop", "roll", "beatjump", "grid", "stems", "fx"];

pub fn pad_mode_index(name: &str) -> Option<usize> {
    PAD_MODES.iter().position(|m| *m == name)
}

/// Rows and columns of a grid: the controller's view (`grid`) or the engine's pad grid (`hello.grid`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridSize {
    pub rows: u8,
    pub columns: u8,
}

/// A deck named directly or through the focused-deck alias.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeckSel {
    Deck(u8),
    Focused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageDir {
    Up,
    Down,
    Left,
    Right,
}

/// A `mapping.*` path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MappingPath {
    Focus,
    FocusCycle,
    DeckFocused(u8),
    PadMode(DeckSel),
    Offset(Axis),
    Move(Axis),
    Page(PageDir),
}

impl MappingPath {
    pub fn parse(path: &str) -> Option<Self> {
        let rest = path.strip_prefix("mapping.")?;
        let deck = |d: &str| d.parse::<u8>().ok().filter(|d| (1..=4).contains(d));
        Some(match rest.split('.').collect::<Vec<_>>().as_slice() {
            ["focus"] => Self::Focus,
            ["focus", "cycle"] => Self::FocusCycle,
            ["deck", d, "focused"] => Self::DeckFocused(deck(d)?),
            ["deck", "focused", "pad_mode"] => Self::PadMode(DeckSel::Focused),
            ["deck", d, "pad_mode"] => Self::PadMode(DeckSel::Deck(deck(d)?)),
            ["grid", "row_offset"] => Self::Offset(Axis::Row),
            ["grid", "column_offset"] => Self::Offset(Axis::Column),
            ["grid", "row_offset", "move"] => Self::Move(Axis::Row),
            ["grid", "column_offset", "move"] => Self::Move(Axis::Column),
            ["grid", "page", "up"] => Self::Page(PageDir::Up),
            ["grid", "page", "down"] => Self::Page(PageDir::Down),
            ["grid", "page", "left"] => Self::Page(PageDir::Left),
            ["grid", "page", "right"] => Self::Page(PageDir::Right),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewKind {
    /// `clip.view.{r}.{c}.<suffix>`
    Clip,
    /// `row.view.{r}.<suffix>`
    Row,
    /// `column.view.{c}.<suffix>`
    Column,
}

/// A control path as a mapping names it; aliases are resolved against [`MappingState`] at dispatch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathRef {
    Engine(String),
    /// `deck.focused.<suffix>`
    Focused(String),
    View { kind: ViewKind, row: u8, column: u8, suffix: String },
    Mapping(MappingPath),
}

/// Where a write or read goes right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    Engine(String),
    Mapping(MappingPath),
    /// A view cell outside the engine grid, or the focused alias with nothing focused.
    Inert,
}

impl PathRef {
    pub fn parse(path: &str) -> Self {
        if path.starts_with("mapping.") {
            if let Some(m) = MappingPath::parse(path) {
                return Self::Mapping(m);
            }
        }
        if let Some(suffix) = path.strip_prefix("deck.focused.") {
            return Self::Focused(suffix.to_string());
        }
        let parts: Vec<&str> = path.splitn(5, '.').collect();
        let n = |s: &str| s.parse::<u8>().ok().filter(|v| (1..=8).contains(v));
        match parts.as_slice() {
            ["clip", "view", r, c, suffix] if n(r).is_some() && n(c).is_some() => {
                return Self::View { kind: ViewKind::Clip, row: n(r).unwrap_or(1), column: n(c).unwrap_or(1), suffix: (*suffix).to_string() }
            }
            ["row", "view", r, rest @ ..] if n(r).is_some() && !rest.is_empty() => {
                return Self::View { kind: ViewKind::Row, row: n(r).unwrap_or(1), column: 1, suffix: rest.join(".") }
            }
            ["column", "view", c, rest @ ..] if n(c).is_some() && !rest.is_empty() => {
                return Self::View { kind: ViewKind::Column, row: 1, column: n(c).unwrap_or(1), suffix: rest.join(".") }
            }
            _ => {}
        }
        Self::Engine(path.to_string())
    }

    /// True for the paths a `schema: 1` file may not use.
    pub fn needs_1_1(&self) -> bool {
        !matches!(self, Self::Engine(_))
    }

    /// The engine path with deck `deck` and engine cell (`row`, `column`) substituted.
    fn concrete(&self, deck: u8, row: u8, column: u8) -> Option<String> {
        match self {
            Self::Engine(p) => Some(p.clone()),
            Self::Focused(suffix) => Some(format!("deck.{deck}.{suffix}")),
            Self::View { kind: ViewKind::Clip, suffix, .. } => Some(format!("clip.{row}.{column}.{suffix}")),
            Self::View { kind: ViewKind::Row, suffix, .. } => Some(format!("row.{row}.{suffix}")),
            Self::View { kind: ViewKind::Column, suffix, .. } => Some(format!("column.{column}.{suffix}")),
            Self::Mapping(_) => None,
        }
    }

    /// The engine path a deck or view alias stands for in the catalog (first focus deck, view cell as is).
    pub fn representative(&self, deck: u8) -> Option<String> {
        match self {
            Self::View { row, column, .. } => self.concrete(deck, *row, *column),
            _ => self.concrete(deck, 1, 1),
        }
    }

    pub fn resolve(&self, state: &MappingState) -> Resolved {
        match self {
            Self::Engine(p) => Resolved::Engine(p.clone()),
            Self::Focused(_) => state.focus.and_then(|d| self.concrete(d, 1, 1)).map_or(Resolved::Inert, Resolved::Engine),
            Self::View { kind, row, column, .. } => {
                let Some(engine) = state.engine else { return Resolved::Inert };
                let r = row + state.row_offset;
                let c = column + state.column_offset;
                let inside = match kind {
                    ViewKind::Clip => r <= engine.rows && c <= engine.columns,
                    ViewKind::Row => r <= engine.rows,
                    ViewKind::Column => c <= engine.columns,
                };
                if inside {
                    self.concrete(1, r, c).map_or(Resolved::Inert, Resolved::Engine)
                } else {
                    Resolved::Inert
                }
            }
            Self::Mapping(MappingPath::PadMode(DeckSel::Focused)) => match state.focus {
                Some(d) => Resolved::Mapping(MappingPath::PadMode(DeckSel::Deck(d))),
                None => Resolved::Inert,
            },
            Self::Mapping(m) => Resolved::Mapping(*m),
        }
    }

    /// Every engine path this reference can resolve to for these focus decks and view offsets.
    pub fn reachable(&self, state: &MappingState) -> Vec<String> {
        match self {
            Self::Engine(p) => vec![p.clone()],
            Self::Focused(_) => state.focus_decks.iter().filter_map(|d| self.concrete(*d, 1, 1)).collect(),
            Self::View { kind, row, column, .. } => {
                let Some(engine) = state.engine else { return Vec::new() };
                let rows: Vec<u8> = (0..=state.max_offset(Axis::Row)).map(|o| row + o).filter(|r| *r <= engine.rows).collect();
                let columns: Vec<u8> = (0..=state.max_offset(Axis::Column)).map(|o| column + o).filter(|c| *c <= engine.columns).collect();
                match kind {
                    ViewKind::Clip => rows.iter().flat_map(|r| columns.iter().filter_map(move |c| self.concrete(1, *r, *c))).collect(),
                    ViewKind::Row => rows.iter().filter_map(|r| self.concrete(1, *r, 1)).collect(),
                    ViewKind::Column => columns.iter().filter_map(|c| self.concrete(1, 1, *c)).collect(),
                }
            }
            Self::Mapping(_) => Vec::new(),
        }
    }
}

/// What one mapping instance holds. Lives in the hardware runtime and is never sent to the engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MappingState {
    focus: Option<u8>,
    focus_decks: Vec<u8>,
    pad_decks: Vec<u8>,
    modes: Vec<usize>,
    /// Index into [`PAD_MODES`] per deck 1..=4.
    pad_mode: [Option<usize>; 4],
    view: Option<GridSize>,
    engine: Option<GridSize>,
    row_offset: u8,
    column_offset: u8,
}

/// The declared defaults a [`MappingState`] starts from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StateSpec {
    pub focus_decks: Vec<u8>,
    pub focus_default: Option<u8>,
    pub pad_decks: Vec<u8>,
    pub modes: Vec<usize>,
    pub mode_default: Option<usize>,
    pub view: Option<GridSize>,
}

impl MappingState {
    /// `engine` is the engine's pad grid (`hello.grid`), `None` without the `pad_grid` feature.
    pub fn new(spec: &StateSpec, engine: Option<GridSize>) -> Self {
        let mut pad_mode = [None; 4];
        for d in &spec.pad_decks {
            pad_mode[usize::from(*d - 1)] = spec.mode_default;
        }
        Self {
            focus: spec.focus_default,
            focus_decks: spec.focus_decks.clone(),
            pad_decks: spec.pad_decks.clone(),
            modes: spec.modes.clone(),
            pad_mode,
            view: spec.view,
            engine,
            row_offset: 0,
            column_offset: 0,
        }
    }

    pub fn focus(&self) -> Option<u8> {
        self.focus
    }

    pub fn pad_mode(&self, deck: u8) -> Option<&'static str> {
        self.pad_mode.get(usize::from(deck).checked_sub(1)?).copied().flatten().map(|i| PAD_MODES[i])
    }

    /// Each deck that holds a pad mode, with its mode.
    pub fn pad_modes(&self) -> Vec<(u8, &'static str)> {
        self.pad_decks.iter().filter_map(|d| self.pad_mode(*d).map(|m| (*d, m))).collect()
    }

    pub fn offset(&self, axis: Axis) -> u8 {
        match axis {
            Axis::Row => self.row_offset,
            Axis::Column => self.column_offset,
        }
    }

    /// The pad mode `deck` reads, through the focus alias.
    pub fn mode_of(&self, deck: DeckSel) -> Option<usize> {
        let d = match deck {
            DeckSel::Deck(d) => d,
            DeckSel::Focused => self.focus?,
        };
        self.pad_mode.get(usize::from(d).checked_sub(1)?).copied().flatten()
    }

    pub fn max_offset(&self, axis: Axis) -> u8 {
        let (Some(engine), Some(view)) = (self.engine, self.view) else { return 0 };
        match axis {
            Axis::Row => engine.rows.saturating_sub(view.rows),
            Axis::Column => engine.columns.saturating_sub(view.columns),
        }
    }

    /// The published value of a `mapping.*` path (already resolved: no `focused`).
    pub fn value(&self, path: MappingPath) -> Option<ControlValue> {
        Some(match path {
            MappingPath::Focus => ControlValue::Number(f64::from(self.focus?)),
            MappingPath::DeckFocused(d) => ControlValue::Bool(self.focus == Some(d)),
            MappingPath::PadMode(sel) => ControlValue::Text(PAD_MODES[self.mode_of(sel)?].to_string()),
            MappingPath::Offset(axis) => ControlValue::Number(f64::from(self.offset(axis))),
            MappingPath::Page(dir) => ControlValue::Bool(match dir {
                PageDir::Up => self.row_offset > 0,
                PageDir::Down => self.row_offset < self.max_offset(Axis::Row),
                PageDir::Left => self.column_offset > 0,
                PageDir::Right => self.column_offset < self.max_offset(Axis::Column),
            }),
            MappingPath::FocusCycle | MappingPath::Move(_) => return None,
        })
    }

    /// Applies a write. Returns true when the state changed. Writes outside the allowed values are
    /// dropped; offsets clamp.
    pub fn write(&mut self, path: MappingPath, value: &ControlValue) -> bool {
        let before = self.clone();
        match (path, value) {
            (MappingPath::Focus, ControlValue::Number(n)) => {
                let d = n.round();
                if let Some(d) = self.focus_decks.iter().copied().find(|x| f64::from(*x) == d) {
                    self.focus = Some(d);
                }
            }
            (MappingPath::FocusCycle, ControlValue::Bool(true)) => {
                if let Some(at) = self.focus.and_then(|f| self.focus_decks.iter().position(|d| *d == f)) {
                    self.focus = Some(self.focus_decks[(at + 1) % self.focus_decks.len()]);
                }
            }
            (MappingPath::PadMode(sel), ControlValue::Text(mode)) => {
                let deck = match sel {
                    DeckSel::Deck(d) => Some(d),
                    DeckSel::Focused => self.focus,
                };
                if let (Some(d), Some(m)) = (deck.filter(|d| self.pad_decks.contains(d)), pad_mode_index(mode).filter(|m| self.modes.contains(m))) {
                    self.pad_mode[usize::from(d - 1)] = Some(m);
                }
            }
            (MappingPath::Offset(axis), ControlValue::Number(n)) => self.set_offset(axis, n.round()),
            (MappingPath::Move(axis), ControlValue::Number(n)) => self.set_offset(axis, f64::from(self.offset(axis)) + n.round()),
            _ => {}
        }
        *self != before
    }

    fn set_offset(&mut self, axis: Axis, value: f64) {
        let clamped = value.clamp(0.0, f64::from(self.max_offset(axis))) as u8;
        match axis {
            Axis::Row => self.row_offset = clamped,
            Axis::Column => self.column_offset = clamped,
        }
    }

    /// Keeps focus, modes and offsets from `previous` (the same device's last state) where they still apply.
    pub fn restore(&mut self, previous: &MappingState) {
        if previous.focus_decks == self.focus_decks {
            self.focus = previous.focus;
        }
        if previous.pad_decks == self.pad_decks && previous.modes == self.modes {
            self.pad_mode = previous.pad_mode;
        }
        if previous.view == self.view {
            self.set_offset(Axis::Row, f64::from(previous.row_offset));
            self.set_offset(Axis::Column, f64::from(previous.column_offset));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(engine: Option<GridSize>) -> MappingState {
        let spec = StateSpec {
            focus_decks: vec![1, 2],
            focus_default: Some(1),
            pad_decks: vec![1, 2],
            modes: vec![0, 4],
            mode_default: Some(0),
            view: Some(GridSize { rows: 2, columns: 4 }),
        };
        MappingState::new(&spec, engine)
    }

    #[test]
    fn view_cells_follow_the_offset_and_outside_cells_are_inert() {
        let mut s = state(Some(GridSize { rows: 8, columns: 8 }));
        let pad = PathRef::parse("clip.view.2.3.launch");
        assert_eq!(pad.resolve(&s), Resolved::Engine("clip.2.3.launch".into()));
        assert!(s.write(MappingPath::Move(Axis::Row), &ControlValue::Number(2.0)));
        assert_eq!(pad.resolve(&s), Resolved::Engine("clip.4.3.launch".into()));
        assert!(s.write(MappingPath::Move(Axis::Row), &ControlValue::Number(100.0)));
        assert_eq!(s.offset(Axis::Row), 6, "clamped to engine rows - view rows");
        assert_eq!(s.value(MappingPath::Page(PageDir::Down)), Some(ControlValue::Bool(false)));
        assert_eq!(s.value(MappingPath::Page(PageDir::Up)), Some(ControlValue::Bool(true)));
        assert_eq!(pad.reachable(&s).len(), 7 * 5, "rows 2..=8 by columns 3..=7");
        let none = state(None);
        assert_eq!(pad.resolve(&none), Resolved::Inert);
        assert!(pad.reachable(&none).is_empty());
        assert_eq!(none.value(MappingPath::Page(PageDir::Down)), Some(ControlValue::Bool(false)));
    }

    #[test]
    fn focus_and_pad_modes_drop_values_they_do_not_offer() {
        let mut s = state(None);
        assert!(!s.write(MappingPath::Focus, &ControlValue::Number(3.0)));
        assert!(s.write(MappingPath::FocusCycle, &ControlValue::Bool(true)));
        assert_eq!(s.focus(), Some(2));
        assert_eq!(PathRef::parse("deck.focused.play").resolve(&s), Resolved::Engine("deck.2.play".into()));
        assert!(!s.write(MappingPath::PadMode(DeckSel::Focused), &ControlValue::Text("loop".into())), "loop is not offered");
        assert!(s.write(MappingPath::PadMode(DeckSel::Focused), &ControlValue::Text("grid".into())));
        assert_eq!((s.pad_mode(1), s.pad_mode(2)), (Some("hotcue"), Some("grid")));
    }
}
