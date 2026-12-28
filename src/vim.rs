use crate::cli::SourceFilter;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum VimMode {
    Normal,
    Preview,
    Search,
    ConfirmDelete,
    Help,
    SoundPicker,
}

impl VimMode {
    pub fn badge(&self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Preview => "PREVIEW",
            Self::Search => "SEARCH",
            Self::ConfirmDelete => "CONFIRM",
            Self::Help => "HELP",
            Self::SoundPicker => "SOUND",
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum LogicalKey {
    Char(char),
    Enter,
    Space,
    Escape,
    Tab,
    BackTab,
    Up,
    Down,
    Left,
    Right,
    Delete,
    Plus,
    Minus,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct KeyInput {
    pub key: LogicalKey,
    pub ctrl: bool,
    pub shift: bool,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct GridContext {
    pub count: usize,
    pub selected: usize,
    pub columns: usize,
    pub page_rows: usize,
    pub has_active_filter: bool,
    pub has_marks: bool,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum VimAction {
    None,
    Select(usize),
    YankImage,
    YankPath,
    OcrSelected,
    PinSelected,
    EditExternal,
    ToggleFavorite,
    ToggleMark,
    ToggleMarkAndNext,
    ClearMarks,
    OpenPreview,
    ClosePreview,
    PreviewStep(i32),
    ZoomIn,
    ZoomOut,
    ZoomReset100,
    ZoomFit,
    EnterSearch,
    ConfirmSearch,
    CancelSearch,
    ClearFilter,
    SwitchSource(SourceFilter),
    CycleSource(i32),
    SaveSelected,
    RequestDelete,
    ConfirmDeleteAction,
    CancelDeleteAction,
    Refresh,
    CaptureRegion,
    RecordRegion,
    ExportGif,
    ToggleHelp,
    OpenSoundPicker,
    CloseSoundPicker,
    SoundMove(i32),
    SoundPreview,
    SoundConfirm,
    SoundBrowseFile,
    Quit,
}

#[derive(Debug, Clone)]
pub struct VimState {
    pub mode: VimMode,
    pub pending_key: Option<char>,
    pre_confirm_mode: VimMode,
    pre_help_mode: VimMode,
    pre_sound_mode: VimMode,
}

impl Default for VimState {
    fn default() -> Self {
        Self::new()
    }
}

impl VimState {
    pub fn new() -> Self {
        Self {
            mode: VimMode::Normal,
            pending_key: None,
            pre_confirm_mode: VimMode::Normal,
            pre_help_mode: VimMode::Normal,
            pre_sound_mode: VimMode::Normal,
        }
    }

    pub fn set_mode(&mut self, mode: VimMode) {
        self.pending_key = None;
        self.mode = mode;
    }

    pub fn handle_key(&mut self, input: KeyInput, ctx: GridContext) -> VimAction {
        match self.mode {
            VimMode::Search => match input.key {
                LogicalKey::Enter => {
                    self.set_mode(VimMode::Normal);
                    VimAction::ConfirmSearch
                }
                LogicalKey::Escape => {
                    self.set_mode(VimMode::Normal);
                    VimAction::CancelSearch
                }
                _ => VimAction::None,
            },
            VimMode::Help => match input.key {
                LogicalKey::Escape | LogicalKey::Char('?') | LogicalKey::Char('q') => {
                    let back = self.pre_help_mode;
                    self.set_mode(back);
                    VimAction::ToggleHelp
                }
                _ => VimAction::None,
            },
            VimMode::ConfirmDelete => match input.key {
                LogicalKey::Char('y') | LogicalKey::Enter => {
                    let back = self.pre_confirm_mode;
                    self.set_mode(back);
                    VimAction::ConfirmDeleteAction
                }
                LogicalKey::Char('n') | LogicalKey::Escape => {
                    let back = self.pre_confirm_mode;
                    self.set_mode(back);
                    VimAction::CancelDeleteAction
                }
                _ => VimAction::None,
            },
            VimMode::SoundPicker => match input.key {
                LogicalKey::Char('j') | LogicalKey::Down => VimAction::SoundMove(1),
                LogicalKey::Char('k') | LogicalKey::Up => VimAction::SoundMove(-1),
                LogicalKey::Char('p') | LogicalKey::Space => VimAction::SoundPreview,
                LogicalKey::Char('f') => VimAction::SoundBrowseFile,
                LogicalKey::Enter => {
                    let back = self.pre_sound_mode;
                    self.set_mode(back);
                    VimAction::SoundConfirm
                }
                LogicalKey::Escape | LogicalKey::Char('q') => {
                    let back = self.pre_sound_mode;
                    self.set_mode(back);
                    VimAction::CloseSoundPicker
                }
                _ => VimAction::None,
            },
            VimMode::Preview => self.handle_preview_key(input, ctx),
            VimMode::Normal => self.handle_normal_key(input, ctx),
        }
    }

    fn handle_normal_key(&mut self, input: KeyInput, ctx: GridContext) -> VimAction {
        let cols = ctx.columns.max(1);
        let half_page = (ctx.page_rows.max(1) / 2).max(1) * cols;

        if self.pending_key == Some('g') {
            self.pending_key = None;
            if input.key == LogicalKey::Char('g') && !input.ctrl {
                return if ctx.count > 0 {
                    VimAction::Select(0)
                } else {
                    VimAction::None
                };
            }
            return VimAction::None;
        }

        if input.ctrl {
            return match input.key {
                LogicalKey::Char('c') => {
                    if ctx.count > 0 {
                        VimAction::YankImage
                    } else {
                        VimAction::None
                    }
                }
                LogicalKey::Char('d') => {
                    if ctx.count > 0 {
                        VimAction::Select((ctx.selected + half_page).min(ctx.count - 1))
                    } else {
                        VimAction::None
                    }
                }
                LogicalKey::Char('u') => {
                    if ctx.count > 0 {
                        VimAction::Select(ctx.selected.saturating_sub(half_page))
                    } else {
                        VimAction::None
                    }
                }
                _ => VimAction::None,
            };
        }

        match input.key {
            LogicalKey::Char('g') => {
                self.pending_key = Some('g');
                VimAction::None
            }
            LogicalKey::Char('G') => {
                if ctx.count > 0 {
                    VimAction::Select(ctx.count - 1)
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('h') | LogicalKey::Left => {
                if ctx.count > 0 {
                    VimAction::Select(ctx.selected.saturating_sub(1))
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('l') | LogicalKey::Right => {
                if ctx.count > 0 {
                    VimAction::Select((ctx.selected + 1).min(ctx.count - 1))
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('j') | LogicalKey::Down => {
                if ctx.count > 0 {
                    VimAction::Select((ctx.selected + cols).min(ctx.count - 1))
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('k') | LogicalKey::Up => {
                if ctx.count > 0 {
                    VimAction::Select(ctx.selected.saturating_sub(cols))
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('y') => {
                if ctx.count > 0 {
                    VimAction::YankImage
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('Y') => {
                if ctx.count > 0 {
                    VimAction::YankPath
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Enter | LogicalKey::Space => {
                if ctx.count > 0 {
                    self.set_mode(VimMode::Preview);
                    VimAction::OpenPreview
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('/') => {
                self.set_mode(VimMode::Search);
                VimAction::EnterSearch
            }
            LogicalKey::Char('1') => VimAction::SwitchSource(SourceFilter::All),
            LogicalKey::Char('2') => VimAction::SwitchSource(SourceFilter::Saved),
            LogicalKey::Char('3') => VimAction::SwitchSource(SourceFilter::Clipboard),
            LogicalKey::Char('4') => VimAction::SwitchSource(SourceFilter::Favorites),
            LogicalKey::Char('5') => VimAction::SwitchSource(SourceFilter::Videos),
            LogicalKey::Char('o') => {
                if ctx.count > 0 {
                    VimAction::OcrSelected
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('p') => {
                if ctx.count > 0 {
                    VimAction::PinSelected
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('e') => {
                if ctx.count > 0 {
                    VimAction::EditExternal
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('*') | LogicalKey::Char('f') => {
                if ctx.count > 0 {
                    VimAction::ToggleFavorite
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('m') => {
                if ctx.count > 0 {
                    VimAction::ToggleMark
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('v') => {
                if ctx.count > 0 {
                    VimAction::ToggleMarkAndNext
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('M') => VimAction::ClearMarks,
            LogicalKey::Tab => {
                if input.shift {
                    VimAction::CycleSource(-1)
                } else {
                    VimAction::CycleSource(1)
                }
            }
            LogicalKey::BackTab => VimAction::CycleSource(-1),
            LogicalKey::Char('s') => {
                if ctx.count > 0 {
                    VimAction::SaveSelected
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('d') | LogicalKey::Delete => {
                if ctx.count > 0 {
                    self.pre_confirm_mode = VimMode::Normal;
                    self.set_mode(VimMode::ConfirmDelete);
                    VimAction::RequestDelete
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('r') => VimAction::Refresh,
            LogicalKey::Char('c') => VimAction::CaptureRegion,
            LogicalKey::Char('R') => VimAction::RecordRegion,
            LogicalKey::Char('x') => {
                if ctx.count > 0 {
                    VimAction::ExportGif
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('S') => {
                self.pre_sound_mode = VimMode::Normal;
                self.set_mode(VimMode::SoundPicker);
                VimAction::OpenSoundPicker
            }
            LogicalKey::Char('?') => {
                self.pre_help_mode = VimMode::Normal;
                self.set_mode(VimMode::Help);
                VimAction::ToggleHelp
            }
            LogicalKey::Escape => {
                if ctx.has_marks {
                    VimAction::ClearMarks
                } else if ctx.has_active_filter {
                    VimAction::ClearFilter
                } else {
                    VimAction::Quit
                }
            }
            LogicalKey::Char('q') => VimAction::Quit,
            _ => VimAction::None,
        }
    }

    fn handle_preview_key(&mut self, input: KeyInput, ctx: GridContext) -> VimAction {
        if input.ctrl {
            return match input.key {
                LogicalKey::Char('c') => VimAction::YankImage,
                _ => VimAction::None,
            };
        }

        match input.key {
            LogicalKey::Char('h') | LogicalKey::Left => VimAction::PreviewStep(-1),
            LogicalKey::Char('l') | LogicalKey::Right => VimAction::PreviewStep(1),
            LogicalKey::Plus | LogicalKey::Char('+') | LogicalKey::Char('=') => VimAction::ZoomIn,
            LogicalKey::Minus | LogicalKey::Char('-') => VimAction::ZoomOut,
            LogicalKey::Char('0') => VimAction::ZoomReset100,
            LogicalKey::Char('f') => VimAction::ZoomFit,
            LogicalKey::Char('y') => VimAction::YankImage,
            LogicalKey::Char('Y') => VimAction::YankPath,
            LogicalKey::Char('o') => VimAction::OcrSelected,
            LogicalKey::Char('p') => VimAction::PinSelected,
            LogicalKey::Char('e') => VimAction::EditExternal,
            LogicalKey::Char('*') => VimAction::ToggleFavorite,
            LogicalKey::Char('s') => VimAction::SaveSelected,
            LogicalKey::Char('S') => {
                self.pre_sound_mode = VimMode::Preview;
                self.set_mode(VimMode::SoundPicker);
                VimAction::OpenSoundPicker
            }
            LogicalKey::Char('d') | LogicalKey::Delete => {
                if ctx.count > 0 {
                    self.pre_confirm_mode = VimMode::Preview;
                    self.set_mode(VimMode::ConfirmDelete);
                    VimAction::RequestDelete
                } else {
                    VimAction::None
                }
            }
            LogicalKey::Char('?') => {
                self.pre_help_mode = VimMode::Preview;
                self.set_mode(VimMode::Help);
                VimAction::ToggleHelp
            }
            LogicalKey::Escape | LogicalKey::Enter | LogicalKey::Space => {
                self.set_mode(VimMode::Normal);
                VimAction::ClosePreview
            }
            LogicalKey::Char('q') => VimAction::Quit,
            _ => VimAction::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: LogicalKey) -> KeyInput {
        KeyInput {
            key: k,
            ctrl: false,
            shift: false,
        }
    }

    fn ch(c: char) -> KeyInput {
        key(LogicalKey::Char(c))
    }

    fn ctrl_ch(c: char) -> KeyInput {
        KeyInput {
            key: LogicalKey::Char(c),
            ctrl: true,
            shift: false,
        }
    }

    fn ctx(selected: usize) -> GridContext {
        GridContext {
            count: 10,
            selected,
            columns: 4,
            page_rows: 4,
            has_active_filter: false,
            has_marks: false,
        }
    }

    #[test]
    fn gg_and_stray_prefix_handling() {
        let mut fsm = VimState::new();
        assert_eq!(fsm.handle_key(ch('g'), ctx(5)), VimAction::None);
        assert_eq!(fsm.handle_key(ch('g'), ctx(5)), VimAction::Select(0));

        // Stray key after first g clears pending state
        assert_eq!(fsm.handle_key(ch('g'), ctx(5)), VimAction::None);
        assert_eq!(fsm.handle_key(ch('x'), ctx(5)), VimAction::None);
        assert_eq!(fsm.handle_key(ch('g'), ctx(5)), VimAction::None);
        assert_eq!(fsm.handle_key(ch('g'), ctx(5)), VimAction::Select(0));

        assert_eq!(fsm.handle_key(ch('G'), ctx(0)), VimAction::Select(9));
    }

    #[test]
    fn grid_jk_clamps_on_partial_last_row_and_half_page() {
        let mut fsm = VimState::new();
        // 10 items, 4 cols: row 0 = 0..4, row 1 = 4..8, row 2 = 8..10
        assert_eq!(fsm.handle_key(ch('j'), ctx(7)), VimAction::Select(9));
        assert_eq!(fsm.handle_key(ch('k'), ctx(9)), VimAction::Select(5));
        assert_eq!(fsm.handle_key(ch('k'), ctx(1)), VimAction::Select(0));
        assert_eq!(fsm.handle_key(ch('h'), ctx(0)), VimAction::Select(0));
        assert_eq!(fsm.handle_key(ctrl_ch('d'), ctx(1)), VimAction::Select(9));
        assert_eq!(fsm.handle_key(ctrl_ch('u'), ctx(9)), VimAction::Select(1));
    }

    #[test]
    fn esc_clears_active_filter_before_quitting() {
        let mut fsm = VimState::new();
        let mut marked_and_filtered = ctx(0);
        marked_and_filtered.has_marks = true;
        marked_and_filtered.has_active_filter = true;
        assert_eq!(
            fsm.handle_key(key(LogicalKey::Escape), marked_and_filtered),
            VimAction::ClearMarks
        );
        let mut filtered = ctx(0);
        filtered.has_active_filter = true;
        assert_eq!(
            fsm.handle_key(key(LogicalKey::Escape), filtered),
            VimAction::ClearFilter
        );
        assert_eq!(
            fsm.handle_key(key(LogicalKey::Escape), ctx(0)),
            VimAction::Quit
        );
    }

    #[test]
    fn new_upgrade_bindings_work_in_normal_and_preview() {
        let mut fsm = VimState::new();
        assert_eq!(
            fsm.handle_key(ch('4'), ctx(0)),
            VimAction::SwitchSource(SourceFilter::Favorites)
        );
        assert_eq!(
            fsm.handle_key(ch('5'), ctx(0)),
            VimAction::SwitchSource(SourceFilter::Videos)
        );
        assert_eq!(fsm.handle_key(ch('R'), ctx(0)), VimAction::RecordRegion);
        assert_eq!(fsm.handle_key(ch('x'), ctx(0)), VimAction::ExportGif);
        assert_eq!(fsm.handle_key(ch('o'), ctx(0)), VimAction::OcrSelected);
        assert_eq!(fsm.handle_key(ch('p'), ctx(0)), VimAction::PinSelected);
        assert_eq!(fsm.handle_key(ch('e'), ctx(0)), VimAction::EditExternal);
        assert_eq!(fsm.handle_key(ch('*'), ctx(0)), VimAction::ToggleFavorite);
        assert_eq!(fsm.handle_key(ch('f'), ctx(0)), VimAction::ToggleFavorite);
        assert_eq!(fsm.handle_key(ch('m'), ctx(0)), VimAction::ToggleMark);
        assert_eq!(
            fsm.handle_key(ch('v'), ctx(0)),
            VimAction::ToggleMarkAndNext
        );
        assert_eq!(fsm.handle_key(ch('M'), ctx(0)), VimAction::ClearMarks);

        assert_eq!(
            fsm.handle_key(key(LogicalKey::Enter), ctx(0)),
            VimAction::OpenPreview
        );
        assert_eq!(fsm.handle_key(ch('o'), ctx(0)), VimAction::OcrSelected);
        assert_eq!(fsm.handle_key(ch('p'), ctx(0)), VimAction::PinSelected);
        assert_eq!(fsm.handle_key(ch('e'), ctx(0)), VimAction::EditExternal);
        assert_eq!(fsm.handle_key(ch('*'), ctx(0)), VimAction::ToggleFavorite);
        assert_eq!(fsm.handle_key(ch('f'), ctx(0)), VimAction::ZoomFit);
    }

    #[test]
    fn confirm_delete_is_strict_and_restores_previous_mode() {
        let mut fsm = VimState::new();
        assert_eq!(fsm.handle_key(ch('d'), ctx(2)), VimAction::RequestDelete);
        assert_eq!(fsm.mode, VimMode::ConfirmDelete);
        assert_eq!(fsm.handle_key(ch('j'), ctx(2)), VimAction::None);
        assert_eq!(fsm.handle_key(ch('q'), ctx(2)), VimAction::None);
        assert_eq!(
            fsm.handle_key(ch('n'), ctx(2)),
            VimAction::CancelDeleteAction
        );
        assert_eq!(fsm.mode, VimMode::Normal);

        // From Preview mode, cancel returns to Preview
        assert_eq!(
            fsm.handle_key(key(LogicalKey::Enter), ctx(2)),
            VimAction::OpenPreview
        );
        assert_eq!(fsm.mode, VimMode::Preview);
        assert_eq!(fsm.handle_key(ch('d'), ctx(2)), VimAction::RequestDelete);
        assert_eq!(
            fsm.handle_key(key(LogicalKey::Enter), ctx(2)),
            VimAction::ConfirmDeleteAction
        );
        assert_eq!(fsm.mode, VimMode::Preview);
    }

    #[test]
    fn preview_and_search_modes() {
        let mut fsm = VimState::new();
        assert_eq!(fsm.handle_key(ch('/'), ctx(0)), VimAction::EnterSearch);
        assert_eq!(fsm.mode, VimMode::Search);
        assert_eq!(fsm.handle_key(ch('a'), ctx(0)), VimAction::None);
        assert_eq!(
            fsm.handle_key(key(LogicalKey::Enter), ctx(0)),
            VimAction::ConfirmSearch
        );
        assert_eq!(fsm.mode, VimMode::Normal);

        assert_eq!(
            fsm.handle_key(key(LogicalKey::Space), ctx(0)),
            VimAction::OpenPreview
        );
        assert_eq!(fsm.handle_key(ch('l'), ctx(0)), VimAction::PreviewStep(1));
        assert_eq!(fsm.handle_key(ch('+'), ctx(0)), VimAction::ZoomIn);
        assert_eq!(fsm.handle_key(ch('0'), ctx(0)), VimAction::ZoomReset100);
        assert_eq!(fsm.handle_key(ch('f'), ctx(0)), VimAction::ZoomFit);
        assert_eq!(fsm.handle_key(ch('y'), ctx(0)), VimAction::YankImage);
        assert_eq!(
            fsm.handle_key(key(LogicalKey::Escape), ctx(0)),
            VimAction::ClosePreview
        );
        assert_eq!(fsm.mode, VimMode::Normal);
    }

    #[test]
    fn sound_picker_mode_navigates_previews_confirms_and_restores_mode() {
        let mut fsm = VimState::new();
        assert_eq!(fsm.handle_key(ch('S'), ctx(0)), VimAction::OpenSoundPicker);
        assert_eq!(fsm.mode, VimMode::SoundPicker);
        assert_eq!(fsm.handle_key(ch('j'), ctx(0)), VimAction::SoundMove(1));
        assert_eq!(fsm.handle_key(ch('k'), ctx(0)), VimAction::SoundMove(-1));
        assert_eq!(fsm.handle_key(ch('p'), ctx(0)), VimAction::SoundPreview);
        assert_eq!(
            fsm.handle_key(key(LogicalKey::Space), ctx(0)),
            VimAction::SoundPreview
        );
        assert_eq!(fsm.handle_key(ch('f'), ctx(0)), VimAction::SoundBrowseFile);
        assert_eq!(
            fsm.handle_key(key(LogicalKey::Enter), ctx(0)),
            VimAction::SoundConfirm
        );
        assert_eq!(fsm.mode, VimMode::Normal);

        // From Preview mode, cancelling SoundPicker restores Preview
        assert_eq!(
            fsm.handle_key(key(LogicalKey::Enter), ctx(0)),
            VimAction::OpenPreview
        );
        assert_eq!(fsm.handle_key(ch('S'), ctx(0)), VimAction::OpenSoundPicker);
        assert_eq!(
            fsm.handle_key(key(LogicalKey::Escape), ctx(0)),
            VimAction::CloseSoundPicker
        );
        assert_eq!(fsm.mode, VimMode::Preview);
    }
}
