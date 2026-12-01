use crossterm::{cursor, queue, terminal};
use std::{
    io::{self, Write},
    sync::Mutex,
};

/// Shared bookkeeping for nested guards.
///
/// Sub-widgets create their own `TerminalGuard` while the parent widget is still alive.
/// Only the *outermost* guard may switch the terminal mode: otherwise the first sub-widget
/// that finishes would leave the parent running in cooked mode (echo on, `Ctrl+C` delivered
/// as `SIGINT` and killing the process silently, line wrap re-enabled and so on).
struct GuardState {
    depth: usize,
    /// Raw mode was already enabled by the host application before the first guard.
    was_raw: bool,
}

static GUARD_STATE: Mutex<GuardState> = Mutex::new(GuardState {
    depth: 0,
    was_raw: false,
});

/// An RAII guard for managing terminal state and cursor visibility.
///
/// Guards are re-entrant: the terminal is configured by the outermost guard and
/// restored only when the outermost guard is dropped.
pub(crate) struct TerminalGuard;

impl TerminalGuard {
    /// Creates a new `TerminalGuard` instance and configures initial terminal mode.
    pub(crate) fn new(show_cursor: bool) -> Self {
        let mut stdout = io::stdout();

        {
            let mut state = GUARD_STATE.lock().unwrap_or_else(|e| e.into_inner());
            if state.depth == 0 {
                state.was_raw = terminal::is_raw_mode_enabled().unwrap_or(false);
                let _ = terminal::enable_raw_mode();
                let _ = queue!(stdout, terminal::DisableLineWrap);
            }
            state.depth += 1;
        }

        if show_cursor {
            let _ = queue!(stdout, cursor::Show);
        } else {
            let _ = queue!(stdout, cursor::Hide);
        }

        let _ = stdout.flush();
        Self
    }

    /// Immediately restores the terminal regardless of nesting depth.
    ///
    /// Used right before `std::process::exit` (destructors are not run there) and
    /// before handing control to a user `on_exit` callback.
    pub(crate) fn restore_now() {
        let mut stdout = io::stdout();
        let was_raw = {
            let state = GUARD_STATE.lock().unwrap_or_else(|e| e.into_inner());
            state.was_raw
        };

        if !was_raw {
            let _ = terminal::disable_raw_mode();
        }
        let _ = queue!(stdout, terminal::EnableLineWrap, cursor::Show);
        let _ = stdout.flush();
    }

    /// Re-enters the managed terminal mode after [`restore_now`](Self::restore_now).
    pub(crate) fn reacquire(show_cursor: bool) {
        let mut stdout = io::stdout();
        let _ = terminal::enable_raw_mode();
        let _ = queue!(stdout, terminal::DisableLineWrap);
        if show_cursor {
            let _ = queue!(stdout, cursor::Show);
        } else {
            let _ = queue!(stdout, cursor::Hide);
        }
        let _ = stdout.flush();
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let mut stdout = io::stdout();

        let is_outermost = {
            let mut state = GUARD_STATE.lock().unwrap_or_else(|e| e.into_inner());
            state.depth = state.depth.saturating_sub(1);
            if state.depth == 0 {
                if !state.was_raw {
                    let _ = terminal::disable_raw_mode();
                }
                true
            } else {
                false
            }
        };

        if is_outermost {
            let _ = queue!(stdout, terminal::EnableLineWrap);
        }
        let _ = queue!(stdout, cursor::Show);
        let _ = stdout.flush();
    }
}
