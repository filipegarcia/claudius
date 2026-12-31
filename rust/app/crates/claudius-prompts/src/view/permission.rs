//! The permission card on screen (`PermissionPrompt.tsx`): one view per
//! request (ChatSurface keys it by `requestId`), reporting the user's
//! choice as a [`PermissionEvent`].

use claudius_a11y::{A11yExt as _, Pressable as _, Role};
use gpui_kit::Focusable as _;
use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, FontWeight, HighlightStyle,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, Window, div, px,
};

use super::feedback;
use super::style::{
    Colors, Look, PANEL_RADIUS, TEXT_SM_LINE, a, backdrop, button, caps, clickable, h, icon,
    inner_radius, panel, pill, plain_icon, step, tint,
};
use crate::permission::{
    AUTO_MODE_UNCHECKED_TEXT, AlwaysRule, CLAUDE_LEAD, Decision, PermissionAction, PermissionCard,
    PermissionForm, docked_hidden_chars_text, hidden_chars_text,
};

/// The deny panel's buttons' padding (`px-3 py-1.5`).
const DENY_BUTTON_PX: f32 = 12.;
const DENY_BUTTON_PY: f32 = 6.;

/// What the user chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PermissionEvent {
    Act(PermissionAction),
}

pub struct PermissionView {
    pub(crate) card: PermissionCard,
    pub(crate) form: PermissionForm,
    colors: Colors,
    feedback: Option<Entity<TextareaState>>,
    /// "Deny without feedback", the decline `defaultToNo` focuses.
    pub(crate) decline: FocusHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<PermissionEvent> for PermissionView {}

impl PermissionView {
    pub fn new(card: PermissionCard, colors: Colors, cx: &mut Context<Self>) -> Self {
        let form = PermissionForm::new(&card);
        PermissionView {
            card,
            form,
            colors,
            feedback: None,
            decline: cx.focus_handle().tab_stop(true),
            _subs: Vec::new(),
        }
    }

    pub fn card(&self) -> &PermissionCard {
        &self.card
    }

    pub fn form(&self) -> &PermissionForm {
        &self.form
    }

    /// "Deny without feedback" (the decline `defaultToNo` focuses).
    pub fn decline_handle(&self) -> &FocusHandle {
        &self.decline
    }

    pub fn set_colors(&mut self, colors: Colors) {
        self.colors = colors;
    }

    /// The deny-feedback box (made when the decline panel first shows).
    pub fn feedback_input(&self) -> Option<Entity<TextareaState>> {
        self.feedback.clone()
    }

    /// Updates the card for the latest request JSON of the same id (a
    /// re-emit) and the queue count; the form stays.
    pub fn refresh(&mut self, card: PermissionCard, cx: &mut Context<Self>) {
        if card != self.card {
            self.card = card;
            cx.notify();
        }
    }

    pub fn act(&mut self, action: PermissionAction, cx: &mut Context<Self>) {
        cx.emit(PermissionEvent::Act(action));
    }

    pub fn resolve(&mut self, d: Decision, cx: &mut Context<Self>) {
        self.act(PermissionAction::Resolve(d), cx);
    }

    fn ensure_feedback(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if let Some(f) = &self.feedback {
            return f.clone();
        }
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(2)
                .padding(feedback::padding())
                .placeholder("Why are you denying this? (sent back to Claude as the deny message)")
        });
        let sub = cx.subscribe(&input, |this: &mut Self, input, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                this.form.feedback = input.read(cx).value().to_string();
            }
        });
        self._subs.push(sub);
        self.feedback = Some(input.clone());
        input
    }

    /// Opens or closes the decline panel; opening focuses the feedback box
    /// (its `autoFocus`), unless `defaultToNo` focuses the decline.
    pub fn toggle_deny(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form.toggle_deny();
        if self.form.show_deny && !self.card.default_to_no {
            let input = self.ensure_feedback(window, cx);
            let handle = input.focus_handle(cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    /// CC 2.1.347 — docked non-blocking card above the composer
    /// (`PermissionPrompt.tsx:199-396`).
    fn render_docked(&mut self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let c = self.colors;
        let card = self.card.clone();
        let amber_fg = tint(&c, "amber-200", "amber-700");
        let amber_icon = tint(&c, "amber-300", "amber-700");
        let row = |sel: &'static str, icon_name: &str, fg, border, bg, body: SharedString| {
            div()
                .debug_selector(move || sel.into())
                .mt(px(4.))
                .flex()
                .items_start()
                .gap(px(6.))
                .rounded(px(4.))
                .border_1()
                .border_color(border)
                .bg(bg)
                .px(px(6.))
                .py(px(2.))
                .text_size(px(11.))
                .line_height(px(15.))
                .text_color(fg)
                .children(icon(icon_name, 12., fg))
                .child(div().min_w_0().flex_1().child(body))
        };

        let mut heading = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(amber_fg)
            .child("Auto mode blocked this, so Claude finished without it. Allow it now?");
        if let Some(agent) = &card.agent_badge {
            heading = heading.child(
                pill(
                    agent.clone(),
                    h(c.accent),
                    a(c.accent, 30.),
                    a(c.accent, 10.),
                )
                .debug_selector(|| "permission-nonblocking-agent-badge".into()),
            );
        }

        let mut title = div()
            .debug_selector(|| "permission-nonblocking-title".into())
            .mt(px(2.))
            .text_size(px(14.))
            .line_height(px(TEXT_SM_LINE))
            .child(card.summary.clone());
        if let Some(mcp_name) = &card.mcp_short_name {
            title = title.child(
                div()
                    .ml(px(6.))
                    .font_family(claudius_gpui_theme::fonts::MONO)
                    .text_size(px(10.))
                    .text_color(h(c.muted))
                    .child(format!("(MCP \u{00B7} {mcp_name})")),
            );
        }

        let mut body = div().min_w_0().flex_1().child(heading).child(title);
        if let Some(d) = &card.description {
            body = body.child(
                div()
                    .debug_selector(|| "permission-nonblocking-description".into())
                    .mt(px(2.))
                    .max_h(px(64.))
                    .overflow_hidden()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(h(c.muted))
                    .child(d.clone()),
            );
        }
        // CC 2.1.353: `<div className="mt-1 text-xs [overflow-wrap:anywhere]">
        // <span className="text-[var(--muted)]">Claude: </span>{…}</div>`.
        if let Some(text) = card.claude_description_text() {
            body = body.child(
                div()
                    .debug_selector(|| "permission-nonblocking-claude-description".into())
                    .mt(px(4.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .child(StyledText::new(text).with_highlights([(
                        0..CLAUDE_LEAD.len(),
                        HighlightStyle {
                            color: Some(h(c.muted)),
                            ..Default::default()
                        },
                    )])),
            );
        }
        if let Some(cmd) = &card.command {
            body = body.child(
                div()
                    .id("permission-nonblocking-command")
                    .debug_selector(|| "permission-nonblocking-command".into())
                    .mt(px(4.))
                    .max_h(px(96.))
                    .overflow_y_scroll()
                    .rounded(px(4.))
                    .bg(h(c.panel_2))
                    .px(px(8.))
                    .py(px(4.))
                    .font_family(claudius_gpui_theme::fonts::MONO)
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .child(cmd.clone())
                    .a11y()
                    .keyboard_scroll(c.accent),
            );
        }
        if let Some(t) = card.hook_text() {
            body = body.child(row(
                "permission-nonblocking-hook-reason",
                "Webhook",
                tint(&c, "sky-200", "sky-700"),
                a(step("sky-500"), 30.),
                a(step("sky-500"), 10.),
                t.into(),
            ));
        }
        if let Some(t) = card.safety_reason_text() {
            body = body.child(row(
                "permission-nonblocking-safety-reason",
                "ShieldAlert",
                amber_fg,
                a(step("amber-500"), 40.),
                a(step("amber-500"), 10.),
                t.into(),
            ));
        }
        if let Some(t) = card.worktree_removal_text() {
            body = body.child(row(
                "permission-nonblocking-worktree-removal",
                "GitBranch",
                amber_fg,
                a(step("amber-500"), 40.),
                a(step("amber-500"), 10.),
                t.into(),
            ));
        }
        if let Some(s) = &card.symlink {
            body = body.child(row(
                "permission-nonblocking-symlink-target",
                "Link2",
                amber_fg,
                a(step("amber-500"), 40.),
                a(step("amber-500"), 10.),
                s.docked_text().into(),
            ));
        }
        if card.show_input_disclosure {
            body = body.child(
                clickable("permission-nonblocking-input-toggle")
                    .mt(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(10.))
                    .text_color(h(c.muted))
                    .hover(move |s| s.text_color(h(c.foreground)))
                    .pressable(Role::Button, card.input_toggle_label(), c.accent)
                    .disclosure(self.form.show_input)
                    .children(plain_icon(
                        if self.form.show_input {
                            "ChevronDown"
                        } else {
                            "ChevronRight"
                        },
                        12.,
                    ))
                    .child(SharedString::from(card.input_toggle_label().to_uppercase()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.form.toggle_input();
                        cx.notify();
                    }))
                    .a11y(),
            );
            if self.form.show_input {
                body = body.child(
                    div()
                        .id("permission-nonblocking-input")
                        .debug_selector(|| "permission-nonblocking-input".into())
                        .mt(px(4.))
                        .max_h(px(160.))
                        .overflow_y_scroll()
                        .rounded(px(4.))
                        .bg(h(c.panel_2))
                        .px(px(8.))
                        .py(px(4.))
                        .font_family(claudius_gpui_theme::fonts::MONO)
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .child(card.input_text.clone()),
                );
            }
        }
        if card.hidden_char_count > 0 {
            body = body.child(
                div()
                    .debug_selector(|| "permission-nonblocking-hidden-chars".into())
                    .mt(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .text_color(amber_icon)
                    .children(icon("Shield", 12., amber_icon))
                    .child(docked_hidden_chars_text(card.hidden_char_count)),
            );
        }

        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .border_t_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 50.))
            .rounded_b(inner_radius(8.))
            .px(px(12.))
            .py(px(8.))
            .child(
                button(
                    "permission-nonblocking-allow-once",
                    "Allow once",
                    Look::Primary,
                    true,
                    false,
                    &c,
                )
                .on_click(cx.listener(|this, _, _, cx| this.resolve(Decision::AllowOnce, cx))),
            );
        if !card.hide_always_buttons {
            let mut always_label = "Allow for this session".to_owned();
            if !card.always_rule_labels.is_empty() {
                always_label.push(' ');
                always_label.push_str(&card.always_rule_labels.join(", "));
            }
            actions = actions.child(
                button(
                    "permission-nonblocking-always",
                    always_label,
                    Look::Secondary,
                    true,
                    false,
                    &c,
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.resolve(Decision::AllowAlwaysSession, cx)),
                ),
            );
        }
        actions = actions.child(
            div().ml_auto().child(
                button(
                    "permission-nonblocking-dismiss",
                    "Dismiss",
                    Look::Secondary,
                    true,
                    false,
                    &c,
                )
                .on_click(cx.listener(|this, _, _, cx| this.resolve(Decision::Deny(None), cx))),
            ),
        );

        div()
            .id("permission-nonblocking")
            .debug_selector(|| "permission-nonblocking".into())
            .role(Role::Region)
            .aria_label("Action auto mode blocked")
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(a(step("amber-500"), 40.))
            .bg(h(c.panel))
            .text_color(h(c.foreground))
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(10.))
                    .child(
                        div()
                            .mt(px(2.))
                            .size(px(24.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .bg(a(step("amber-500"), 15.))
                            .children(icon("ShieldAlert", 14., amber_icon)),
                    )
                    .child(body),
            )
            .child(actions)
            .into_any_element()
    }
}

impl Render for PermissionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.card.non_blocking {
            return self.render_docked(cx);
        }
        let c = self.colors;
        let card = self.card.clone();
        let show_deny = self.form.show_deny;
        let feedback = show_deny.then(|| self.ensure_feedback(window, cx));
        let amber_fg = tint(&c, "amber-300", "amber-700");

        // Header: the shield, the labels and badges, the summary rows.
        // `flex items-center gap-2 text-[11px]` (PermissionPrompt.tsx:158):
        // the caps' 16.5 px line, or a pill's 19.5 px with the caps centered.
        let mut badges = div()
            .debug_selector(|| "permission-caps-row".into())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(caps("Permission required", &c).debug_selector(|| "permission-caps".into()));
        if let Some(q) = &card.queue_label {
            badges = badges.child(
                pill(q.clone(), h(c.foreground), h(c.border), h(c.panel_2))
                    .debug_selector(|| "permission-queue-count".into()),
            );
        }
        if let Some(agent) = &card.agent_badge {
            badges = badges.child(
                pill(
                    agent.clone(),
                    h(c.accent),
                    a(c.accent, 30.),
                    a(c.accent, 10.),
                )
                .debug_selector(|| "permission-agent-badge".into()),
            );
        }
        if let Some(m) = &card.mcp_badge {
            let (fg, border, bg) = if m.sdk {
                (h(c.accent), a(c.accent, 30.), a(c.accent, 10.))
            } else {
                (
                    amber_fg,
                    a(step("amber-500"), 30.),
                    a(step("amber-500"), 10.),
                )
            };
            badges = badges.child(
                pill(m.text.clone(), fg, border, bg)
                    .debug_selector(|| "permission-mcp-source-badge".into()),
            );
        }
        let note = |sel: &'static str, icon_name: &str, fg, border, bg, body: SharedString| {
            div()
                .debug_selector(move || sel.into())
                .mt(px(6.))
                .flex()
                .items_start()
                .gap(px(6.))
                .rounded(px(4.))
                .border_1()
                .border_color(border)
                .bg(bg)
                .px(px(8.))
                .py(px(4.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(fg)
                .children(icon(icon_name, 12., fg))
                .child(div().min_w_0().flex_1().child(body))
        };
        let mut head = div().min_w_0().flex_1().child(badges).child(
            div()
                .debug_selector(|| "permission-summary".into())
                .mt(px(2.))
                .text_size(px(14.))
                .line_height(px(TEXT_SM_LINE))
                .font_weight(FontWeight::MEDIUM)
                .child(card.summary.clone()),
        );
        if let Some(d) = &card.description {
            head = head.child(
                div()
                    .debug_selector(|| "permission-description".into())
                    .mt(px(4.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(h(c.muted))
                    .child(d.clone()),
            );
        }
        if let Some(t) = card.hook_text() {
            head = head.child(note(
                "permission-hook-reason",
                "Webhook",
                tint(&c, "sky-200", "sky-700"),
                a(step("sky-500"), 30.),
                a(step("sky-500"), 10.),
                t.into(),
            ));
        }
        if card.auto_mode_unchecked {
            head = head.child(note(
                "permission-auto-mode-unchecked",
                "ShieldAlert",
                tint(&c, "amber-200", "amber-700"),
                a(step("amber-500"), 40.),
                a(step("amber-500"), 10.),
                AUTO_MODE_UNCHECKED_TEXT.into(),
            ));
        }
        if let Some(t) = card.safety_reason_text() {
            head = head.child(note(
                "permission-safety-reason",
                "ShieldAlert",
                tint(&c, "amber-200", "amber-700"),
                a(step("amber-500"), 40.),
                a(step("amber-500"), 10.),
                t.into(),
            ));
        }
        if let Some(t) = card.worktree_removal_text() {
            head = head.child(note(
                "permission-worktree-removal",
                "GitBranch",
                tint(&c, "amber-200", "amber-700"),
                a(step("amber-500"), 40.),
                a(step("amber-500"), 10.),
                t.into(),
            ));
        }
        if let Some(s) = &card.symlink {
            head = head.child(note(
                "permission-symlink-target",
                "Link2",
                tint(&c, "amber-200", "amber-700"),
                a(step("amber-500"), 40.),
                a(step("amber-500"), 10.),
                s.text().into(),
            ));
        }
        let header = div()
            .debug_selector(|| "permission-header".into())
            .flex()
            .items_start()
            .gap(px(12.))
            .border_b_1()
            .border_color(h(c.border))
            .px(px(16.))
            .py(px(12.))
            .child(
                div()
                    .debug_selector(|| "permission-icon".into())
                    .mt(px(2.))
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .bg(a(c.accent, 15.))
                    .children(icon("Shield", 14., h(c.accent))),
            )
            .child(head);

        // The tool input, folded; the hidden-character banner.
        let mut input = div().px(px(16.)).py(px(12.)).child(
            clickable("permission-input-toggle")
                .mb(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(10.))
                .text_color(h(c.muted))
                .hover(move |s| s.text_color(h(c.foreground)))
                .pressable(Role::Button, card.input_toggle_label(), c.accent)
                .disclosure(self.form.show_input)
                .children(plain_icon(
                    if self.form.show_input {
                        "ChevronDown"
                    } else {
                        "ChevronRight"
                    },
                    12.,
                ))
                .child(SharedString::from(card.input_toggle_label().to_uppercase()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.form.toggle_input();
                    cx.notify();
                }))
                .a11y(),
        );
        if card.hidden_char_count > 0 {
            input = input.child(
                note(
                    "permission-hidden-chars",
                    "Shield",
                    amber_fg,
                    a(step("amber-500"), 40.),
                    a(step("amber-500"), 10.),
                    hidden_chars_text(card.hidden_char_count).into(),
                )
                .mt_0()
                .mb(px(8.)),
            );
        }
        if self.form.show_input {
            input = input.child(
                div()
                    .id("permission-input")
                    .debug_selector(|| "permission-input".into())
                    .max_h(px(240.))
                    .overflow_y_scroll()
                    .rounded(px(4.))
                    .bg(h(c.panel_2))
                    .p(px(8.))
                    .font_family(claudius_gpui_theme::fonts::MONO)
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .child(card.input_text.clone()),
            );
        }

        // CC 2.1.328 — cap the card to the window (`max-h-[calc(100dvh-2rem)]
        // w-[min(620px,92vw)]`), keep the answer buttons and deny panel pinned
        // at the bottom (`flex_none`), and let everything above them scroll.
        let vp = window.viewport_size();
        let card_w = f32::from(vp.width * 0.92).min(620.);
        let card_max_h = (vp.height - px(32.)).max(px(0.));
        let mut scroll_body = div()
            .id("permission-scroll")
            .debug_selector(|| "permission-scroll".into())
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .child(header)
            .child(input);

        if card.auto_mode_tip {
            scroll_body = scroll_body.child(
                div()
                    .debug_selector(|| "permission-auto-mode-tip".into())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .border_t_1()
                    .border_color(h(c.border))
                    .bg(a(c.accent, 5.))
                    .px(px(16.))
                    .py(px(8.))
                    .text_size(px(12.))
                    .text_color(h(c.muted))
                    .children(icon("Lightbulb", 14., h(c.accent)))
                    .child("Tip: Auto mode runs safe commands like this without asking each time.")
                    .child(
                        div().ml_auto().child(
                            button(
                                "permission-auto-mode-switch",
                                "Yes, and switch to auto mode",
                                Look::AccentSoft,
                                true,
                                false,
                                &c,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(PermissionAction::SwitchToAutoAndAllow, cx)
                            })),
                        ),
                    ),
            );
        }

        if let Some(rule) = &card.always_rule {
            let code = |t: String, fg| {
                div()
                    .rounded(px(3.))
                    .bg(h(c.panel))
                    .px(px(4.))
                    .font_family(claudius_gpui_theme::fonts::MONO)
                    .text_color(fg)
                    .child(t)
            };
            let line = match rule {
                AlwaysRule::Narrow(labels) => {
                    let mut l = div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(3.))
                        .child("\u{201C}Always\u{201D} saves");
                    for (i, label) in labels.iter().enumerate() {
                        let sep = if i + 1 < labels.len() { "," } else { "" };
                        l = l.child(
                            div()
                                .flex()
                                .child(code(label.clone(), h(c.foreground)))
                                .child(sep),
                        );
                    }
                    l.child("\u{2014} not the whole tool.")
                }
                AlwaysRule::WholeTool(tool) => div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(3.))
                    .text_color(tint(&c, "amber-400", "amber-700"))
                    .child("\u{201C}Always\u{201D} saves the whole")
                    .child(code(tool.clone(), tint(&c, "amber-400", "amber-700")))
                    .child("tool \u{2014} every call it can make, not just this one."),
            };
            scroll_body = scroll_body.child(
                div()
                    .debug_selector(|| "permission-always-rule".into())
                    .border_t_1()
                    .border_color(h(c.border))
                    .bg(a(c.panel_2, 50.))
                    .px(px(16.))
                    .pt(px(8.))
                    .text_size(px(11.))
                    .text_color(h(c.muted))
                    .child(line),
            );
        }

        let root = panel(&c, card_w)
            .max_w_auto()
            .max_h(card_max_h)
            .debug_selector(|| "permission-modal".into())
            .child(scroll_body);

        let mut buttons = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .border_t_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 50.))
            // The card's last row unless the deny panel opens under it: its
            // background on the card's inner curve (U21c2y).
            .when(feedback.is_none(), |d| {
                d.rounded_b(inner_radius(PANEL_RADIUS))
            })
            .px(px(16.))
            .py(px(12.))
            .child(
                button(
                    "permission-allow-once",
                    "Allow once",
                    Look::Primary,
                    false,
                    false,
                    &c,
                )
                .on_click(cx.listener(|this, _, _, cx| this.resolve(Decision::AllowOnce, cx))),
            );
        if !card.hide_always_buttons {
            buttons =
                buttons
                    .child(
                        button(
                            "permission-allow-session",
                            "Always (session)",
                            Look::Secondary,
                            false,
                            false,
                            &c,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.resolve(Decision::AllowAlwaysSession, cx)
                        })),
                    )
                    .child(
                        button(
                            "permission-allow-project",
                            "Always (project)",
                            Look::Secondary,
                            false,
                            false,
                            &c,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.resolve(Decision::AllowAlwaysSave("projectSettings"), cx)
                        })),
                    )
                    .child(
                        button(
                            "permission-allow-user",
                            "Always (user)",
                            Look::Secondary,
                            false,
                            false,
                            &c,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.resolve(Decision::AllowAlwaysSave("userSettings"), cx)
                        })),
                    );
        }
        buttons = buttons.child(
            div().ml_auto().child(
                button(
                    "permission-deny-toggle",
                    if show_deny {
                        "Cancel deny"
                    } else {
                        "Deny\u{2026}"
                    },
                    Look::Danger,
                    false,
                    false,
                    &c,
                )
                .disclosure(show_deny)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_deny(window, cx))),
            ),
        );
        let mut footer = div().flex_none().child(buttons);

        if let Some(feedback) = feedback {
            let decline_focused = self.decline.is_focused(window);
            footer = footer.child(
                div()
                    .debug_selector(|| "permission-deny-panel".into())
                    .border_t_1()
                    .border_color(h(c.border))
                    .bg(a(c.panel, 60.))
                    .rounded_b(inner_radius(PANEL_RADIUS))
                    .px(px(16.))
                    .py(px(12.))
                    // The plan card's feedback field (U43b): the label 13 px
                    // down, the 50 px box 32 down, then the 7 px its line
                    // descends below it before the `mt-2` row (97 px down,
                    // Chromium's 139 px panel).
                    .child(feedback::label(
                        "Optional feedback for Claude",
                        "permission-deny-label",
                        &c,
                    ))
                    .child(feedback::textarea(
                        &feedback,
                        "permission-deny-feedback",
                        &c,
                        window,
                        cx,
                    ))
                    // `px-3 py-1.5 text-xs` (PermissionPrompt.tsx:693, :699):
                    // the small buttons' type at the full ones' padding, 30
                    // px tall.
                    .child(
                        div()
                            .debug_selector(|| "permission-deny-row".into())
                            .mt(px(8.))
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                button(
                                    "permission-deny-plain",
                                    "Deny without feedback",
                                    Look::Secondary,
                                    true,
                                    false,
                                    &c,
                                )
                                .px(px(DENY_BUTTON_PX))
                                .py(px(DENY_BUTTON_PY))
                                .track_focus(&self.decline)
                                .when(decline_focused, |b| b.border_color(h(c.accent)))
                                .on_click(cx.listener(
                                    |this, _, _, cx| this.resolve(Decision::Deny(None), cx),
                                )),
                            )
                            .child(
                                button(
                                    "permission-deny-with-feedback",
                                    "Deny with feedback",
                                    Look::DangerSolid,
                                    true,
                                    false,
                                    &c,
                                )
                                .px(px(DENY_BUTTON_PX))
                                .py(px(DENY_BUTTON_PY))
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let d = Decision::deny_with(&this.form.feedback);
                                        this.resolve(d, cx)
                                    },
                                )),
                            ),
                    ),
            );
        }

        let root = root.child(footer);

        backdrop("permission-backdrop")
            .child(root)
            .into_any_element()
    }
}
