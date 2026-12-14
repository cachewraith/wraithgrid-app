//! Mouse reporting (#225): a program that asks for the mouse (DECSET 1000/1002/1003, a TUI
//! with clickable parts) gets presses, releases, drags and the wheel as escape sequences, in
//! SGR form (1006) when it asked for that, else the classic X10 bytes (UTF-8 coordinates with
//! 1005). Shift held keeps the terminal's own selection, as xterm does.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
    /// Motion with no button down (mode 1003).
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Press,
    Release,
    Motion,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

/// What the program asked for, from the terminal's modes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modes {
    /// 1000: presses and releases.
    pub click: bool,
    /// 1002: and motion while a button is down.
    pub drag: bool,
    /// 1003: and all motion.
    pub motion: bool,
    pub sgr: bool,
    pub utf8: bool,
}

impl Modes {
    pub fn any(self) -> bool {
        self.click || self.drag || self.motion
    }
}

/// The bytes for one mouse event at 0-based `col`, `row`; None when the program didn't ask
/// for this kind of event, or the place can't be said in its encoding.
pub fn report(
    button: Button,
    action: Action,
    mods: Mods,
    (col, row): (usize, usize),
    m: Modes,
) -> Option<Vec<u8>> {
    if !m.any() {
        return None;
    }
    let wheel = matches!(button, Button::WheelUp | Button::WheelDown);
    match action {
        Action::Motion if !(m.motion || (m.drag && button != Button::None)) => return None,
        // The wheel has no release.
        Action::Release if wheel => return None,
        _ => {}
    }
    let mut code: u32 = match button {
        Button::Left => 0,
        Button::Middle => 1,
        Button::Right => 2,
        Button::None => 3,
        Button::WheelUp => 64,
        Button::WheelDown => 65,
    };
    if action == Action::Motion {
        code += 32;
    }
    if mods.shift {
        code += 4;
    }
    if mods.alt {
        code += 8;
    }
    if mods.ctrl {
        code += 16;
    }
    let (x, y) = (col as u32 + 1, row as u32 + 1);
    if m.sgr {
        let end = if action == Action::Release { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{x};{y}{end}").into_bytes());
    }
    // X10: a release is button 3, whichever was let go.
    if action == Action::Release {
        code = (code & !3) | 3;
    }
    let mut out = b"\x1b[M".to_vec();
    out.push((32 + code) as u8);
    for v in [x, y] {
        let v = 32 + v;
        if m.utf8 {
            out.extend(char::from_u32(v).filter(|_| v < 2048)?.to_string().bytes());
        } else if v <= 255 {
            out.push(v as u8);
        } else {
            return None;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLICK: Modes = Modes {
        click: true,
        drag: false,
        motion: false,
        sgr: false,
        utf8: false,
    };

    #[test]
    fn nothing_is_sent_unless_asked() {
        let none = Modes::default();
        assert_eq!(
            report(Button::Left, Action::Press, Mods::default(), (0, 0), none),
            None
        );
    }

    #[test]
    fn sgr_presses_and_releases() {
        let m = Modes { sgr: true, ..CLICK };
        let r = |b, a, mods| report(b, a, mods, (4, 9), m).map(|v| String::from_utf8(v).unwrap());
        assert_eq!(
            r(Button::Left, Action::Press, Mods::default()).as_deref(),
            Some("\x1b[<0;5;10M")
        );
        assert_eq!(
            r(Button::Left, Action::Release, Mods::default()).as_deref(),
            Some("\x1b[<0;5;10m")
        );
        let ctrl = Mods {
            ctrl: true,
            ..Mods::default()
        };
        assert_eq!(
            r(Button::Right, Action::Press, ctrl).as_deref(),
            Some("\x1b[<18;5;10M")
        );
        assert_eq!(
            r(Button::WheelDown, Action::Press, Mods::default()).as_deref(),
            Some("\x1b[<65;5;10M")
        );
        assert_eq!(r(Button::WheelUp, Action::Release, Mods::default()), None);
    }

    #[test]
    fn x10_bytes_and_their_limit() {
        let got = report(Button::Left, Action::Press, Mods::default(), (0, 0), CLICK).unwrap();
        assert_eq!(got, b"\x1b[M !!");
        let up = report(
            Button::Middle,
            Action::Release,
            Mods::default(),
            (1, 2),
            CLICK,
        )
        .unwrap();
        assert_eq!(up, b"\x1b[M#\"#");
        assert_eq!(
            report(
                Button::Left,
                Action::Press,
                Mods::default(),
                (300, 0),
                CLICK
            ),
            None
        );
        let utf8 = Modes {
            utf8: true,
            ..CLICK
        };
        let far = report(Button::Left, Action::Press, Mods::default(), (300, 0), utf8).unwrap();
        assert_eq!(String::from_utf8(far[4..].to_vec()).unwrap(), "\u{14d}!");
    }

    #[test]
    fn motion_only_when_asked() {
        let drag = Modes {
            drag: true,
            sgr: true,
            ..CLICK
        };
        let mv = |b, m| report(b, Action::Motion, Mods::default(), (0, 0), m);
        assert_eq!(mv(Button::Left, drag).unwrap(), b"\x1b[<32;1;1M");
        assert_eq!(mv(Button::None, drag), None);
        assert_eq!(mv(Button::Left, CLICK), None);
        let all = Modes {
            motion: true,
            sgr: true,
            ..CLICK
        };
        assert_eq!(mv(Button::None, all).unwrap(), b"\x1b[<35;1;1M");
    }
}
