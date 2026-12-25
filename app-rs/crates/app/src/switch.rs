//! The app's on/off switch (`.sw`, #201): the gpui-component `Switch` API the views use, drawn
//! as a 32×18 track with a 14px white knob that slides across (160ms, the UI ease) while the track's color follows. With motion off it just is where it ends.

use crate::tokens::cpx;
use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

type Handler = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    checked: bool,
    color: Option<Hsla>,
    label: Option<SharedString>,
    a11y: Option<SharedString>,
    handler: Option<Handler>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Switch {
            id: id.into(),
            checked: false,
            color: None,
            label: None,
            a11y: None,
            handler: None,
        }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.a11y = Some(label.into());
        self
    }

    /// Called with the value asked for (the owner sets it and redraws).
    pub fn on_click(mut self, f: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.handler = Some(Rc::new(f));
        self
    }
}

/// Where the knob is (0 off, 1 on) and the track's mix toward the "on" color.
fn knob_at(on: bool, t: f32) -> f32 {
    if on {
        t
    } else {
        1. - t
    }
}

impl RenderOnce for Switch {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let off_fill = theme.foreground.opacity(0.17);
        let on_fill = self.color.unwrap_or(theme.primary);
        let key = SharedString::from(format!("sw-{:?}", self.id));
        let count = crate::motion::track(&key, self.checked);
        let checked = self.checked;
        let track = move |at: f32| {
            div()
                .relative()
                .flex_none()
                .w(cpx(32.))
                .h(cpx(18.))
                .rounded_full()
                .bg(crate::motion::mix(off_fill, on_fill, at))
                .child(
                    div()
                        .absolute()
                        .top(cpx(2.))
                        .left(cpx(2. + 14. * at))
                        .size(cpx(14.))
                        .rounded_full()
                        .bg(white())
                        .shadow(vec![BoxShadow {
                            color: hsla(0., 0., 0., 0.3),
                            offset: point(px(0.), px(1.)),
                            blur_radius: cpx(3.),
                            spread_radius: px(0.),
                            inset: false,
                        }]),
                )
        };
        let knob: AnyElement = if count == 0 {
            track(if checked { 1. } else { 0. }).into_any_element()
        } else {
            crate::motion::animate(
                track(knob_at(checked, 0.)),
                SharedString::from(format!("{key}-{count}")),
                crate::tokens::MID,
                crate::motion::ui_ease(),
                move |_, t| track(knob_at(checked, t)),
            )
        };
        let name = self.a11y.clone().or(self.label.clone()).unwrap_or_default();
        let handler = self.handler.clone();
        div()
            .id(self.id)
            .role(Role::Switch)
            .aria_label(name)
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .flex()
            .items_center()
            .gap(cpx(8.))
            .cursor_pointer()
            .child(knob)
            .when_some(self.label, |d, l| {
                d.child(div().text_size(rems(0.8125)).child(l))
            })
            .when_some(handler, |d, h| {
                d.on_click(move |_, window, cx| h(&!checked, window, cx))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::knob_at;

    #[test]
    fn the_knob_goes_toward_the_new_side() {
        assert_eq!(knob_at(true, 0.), 0.);
        assert_eq!(knob_at(true, 1.), 1.);
        assert_eq!(knob_at(false, 0.), 1.);
        assert_eq!(knob_at(false, 1.), 0.);
    }
}
