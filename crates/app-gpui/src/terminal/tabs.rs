use super::*;

struct Label(gpui::SharedString);

impl Render for Label {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(9.))
            .py(px(5.))
            .rounded(px(6.))
            .shadow_md()
            .border_1()
            .border_color(theme::border_strong())
            .bg(theme::bg_elevated())
            .text_size(px(12.))
            .text_color(theme::text_primary())
            .child(self.0.clone())
    }
}

pub(super) fn hint(
    text: impl Into<gpui::SharedString>,
) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Label(text.clone())).into()
}
