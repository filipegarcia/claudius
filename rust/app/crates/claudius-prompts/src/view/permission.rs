//! The permission card on screen (`PermissionPrompt.tsx`): one view per
//! request (ChatSurface keys it by `requestId`), reporting the user's
//! choice as a [`PermissionEvent`].

use claudius_a11y::{A11yExt as _, FocusScroll as _, Pressable as _, Role, scroll_by_key};
use claudius_gpui_theme::fonts;
use claudius_gpui_theme::thin_scroll::thin_scroll_y;
use gpui_kit::Focusable as _;
use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, FontWeight, HighlightStyle,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, Subscription,
    TextLayout, Window, div, px, relative,
};

use super::feedback;
use super::style::{
    Colors, Look, PAGE_LEADING, PANEL_RADIUS, TEXT_SM_LINE, a, backdrop, button, caps, clickable,
    h, hinted, icon, inner_radius, panel, pill, plain_icon, said, step, tint, titled,
    wrapping_button,
};
use crate::permission::{
    AUTO_MODE_UNCHECKED_TEXT, AlwaysRule, CLAUDE_LEAD, Decision, PermissionAction, PermissionCard,
    PermissionForm, docked_hidden_chars_text, hidden_chars_text,
};

/// The deny panel's buttons' padding (`px-3 py-1.5`).
const DENY_BUTTON_PX: f32 = 12.;
const DENY_BUTTON_PY: f32 = 6.;

const AUTO_MODE_TIP: &str = "Tip: Auto mode runs safe commands like this without asking each time.";

const SYMLINK_TITLE: &str =
    "The path in this request is a symbolic link \u{2014} this is the file it actually resolves to";
const MCP_TITLE: &str = "Which MCP server is serving this tool, and where its definition came from";

/// The description's `max-h-32`.
const DESCRIPTION_MAX_H: f32 = 128.;

/// A line of text and the ranges of its `<code>` parts, each with a no-break
/// space at both ends for its `px-1`. One run of text, so a long rule wraps
/// as the browser's inline text does.
type CodeLine = (String, Vec<std::ops::Range<usize>>);

fn push_code((text, codes): &mut CodeLine, code: &str) {
    let from = text.len();
    text.push('\u{00A0}');
    text.push_str(code);
    text.push('\u{00A0}');
    codes.push(from..text.len());
}

/// `"Always" saves {rules} - not the whole tool.`
fn always_narrow_line(labels: &[String]) -> CodeLine {
    let mut line = ("\u{201C}Always\u{201D} saves ".to_owned(), Vec::new());
    for (i, label) in labels.iter().enumerate() {
        if i > 0 {
            line.0.push_str(", ");
        }
        push_code(&mut line, label);
    }
    line.0.push_str(" \u{2014} not the whole tool.");
    line
}

/// `"Always" saves the whole {tool} tool - every call it can make...`
fn always_tool_line(tool: &str) -> CodeLine {
    let mut line = (
        "\u{201C}Always\u{201D} saves the whole ".to_owned(),
        Vec::new(),
    );
    push_code(&mut line, tool);
    line.0
        .push_str(" tool \u{2014} every call it can make, not just this one.");
    line
}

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
    /// The docked card itself (`tabIndex={-1}`).
    docked: FocusHandle,
    /// The scroll of everything above the answer buttons.
    scroll: ScrollHandle,
    /// The "Always" line as last drawn (the tests read its lines).
    always_layout: Option<TextLayout>,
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
            docked: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            always_layout: None,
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

    /// The docked card's own focus, off the Tab order.
    pub fn docked_handle(&self) -> &FocusHandle {
        &self.docked
    }

    /// The scroll of everything above the answer buttons.
    pub fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// The "Always" line as last drawn: its lines, for the tests.
    pub fn always_layout(&self) -> Option<TextLayout> {
        self.always_layout.clone()
    }

    /// A scroll key on one of the card's controls scrolls the request, so
    /// the keyboard reaches all of it from the answer buttons too.
    fn scroll_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let typing = self
            .feedback
            .as_ref()
            .is_some_and(|f| f.focus_handle(cx).is_focused(window));
        if !typing && scroll_by_key(&self.scroll, &e.keystroke, window) {
            cx.stop_propagation();
        }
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
        let approves = SharedString::from(card.approval_description());
        let amber_fg = tint(&c, "amber-200", "amber-700");
        let amber_icon = tint(&c, "amber-300", "amber-700");
        let row = |sel: &'static str,
                   title: &'static str,
                   icon_name: &str,
                   fg,
                   border,
                   bg,
                   body: SharedString| {
            hinted(div().id(SharedString::from(format!("{sel}-row"))), title)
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
                .child(
                    said(div().min_w_0().flex_1().child(body.clone()), sel, body)
                        .when(!title.is_empty(), |d| d.aria_description(title))
                        .a11y(),
                )
        };

        const HEADING: &str =
            "Auto mode blocked this, so Claude finished without it. Allow it now?";
        let mut heading = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(amber_fg)
            .child(said(
                div().child(HEADING),
                "permission-nonblocking-heading",
                HEADING,
            ));
        if let Some(agent) = &card.agent_badge {
            heading = heading.child(
                said(
                    pill(
                        agent.clone(),
                        h(c.accent),
                        a(c.accent, 30.),
                        a(c.accent, 10.),
                    ),
                    "permission-nonblocking-agent-badge",
                    agent.clone(),
                )
                .debug_selector(|| "permission-nonblocking-agent-badge".into()),
            );
        }

        let mut title = div()
            .debug_selector(|| "permission-nonblocking-title".into())
            .mt(px(2.))
            .text_size(px(14.))
            .line_height(px(TEXT_SM_LINE))
            .child(said(
                div().child(card.summary.clone()),
                "permission-nonblocking-summary",
                card.summary.clone(),
            ));
        if let Some(mcp_name) = &card.mcp_short_name {
            let source = format!("(MCP \u{00B7} {mcp_name})");
            title = title.child(said(
                div()
                    .ml(px(6.))
                    .font_family(claudius_gpui_theme::fonts::MONO)
                    .text_size(px(10.))
                    .text_color(h(c.muted))
                    .child(source.clone()),
                "permission-nonblocking-mcp",
                source,
            ));
        }

        let mut body = div().min_w_0().flex_1().child(heading).child(title);
        if let Some(d) = &card.description {
            body = body.child(
                div()
                    .id("permission-nonblocking-description-box")
                    .debug_selector(|| "permission-nonblocking-description".into())
                    .mt(px(2.))
                    .max_h(px(64.))
                    .overflow_y_scroll()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(h(c.muted))
                    .child(said(
                        div()
                            .debug_selector(|| "permission-nonblocking-description-text".into())
                            .child(d.clone()),
                        "permission-nonblocking-description",
                        d.clone(),
                    ))
                    .a11y()
                    .keyboard_scroll(c.accent),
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
                    .child(said(
                        div().child(StyledText::new(text.clone()).with_highlights([(
                            0..CLAUDE_LEAD.len(),
                            HighlightStyle {
                                color: Some(h(c.muted)),
                                ..Default::default()
                            },
                        )])),
                        "permission-nonblocking-claude-description",
                        text,
                    )),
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
                    .child(said(
                        div().child(cmd.clone()),
                        "permission-nonblocking-command-text",
                        cmd.clone(),
                    ))
                    .a11y()
                    .keyboard_scroll(c.accent),
            );
        }
        if let Some(t) = card.hook_text() {
            body = body.child(row(
                "permission-nonblocking-hook-reason",
                "A PreToolUse hook answered 'ask' for this call",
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
                "One of Claude Code's safety checks flagged this call",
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
                "",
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
                SYMLINK_TITLE,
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
                        .child(said(
                            div().child(card.input_text.clone()),
                            "permission-nonblocking-input-text",
                            card.input_text.clone(),
                        ))
                        .a11y()
                        .keyboard_scroll(c.accent),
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
                    .child(said(
                        div().child(docked_hidden_chars_text(card.hidden_char_count)),
                        "permission-nonblocking-hidden-chars",
                        docked_hidden_chars_text(card.hidden_char_count),
                    )),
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
                .aria_description(approves.clone())
                .on_click(cx.listener(|this, _, _, cx| this.resolve(Decision::AllowOnce, cx))),
            );
        if !card.hide_always_buttons {
            let mut always_label = "Allow for this session".to_owned();
            if !card.always_rule_labels.is_empty() {
                always_label.push(' ');
                always_label.push_str(&card.always_rule_labels.join(", "));
            }
            actions = actions.child(
                titled(
                    wrapping_button(
                        "permission-nonblocking-always",
                        always_label,
                        Look::Secondary,
                        &c,
                    ),
                    card.always_title(),
                    &approves,
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.resolve(Decision::AllowAlwaysSession, cx)),
                ),
            );
        }
        actions = actions.child(
            div().ml_auto().child(
                titled(
                    button(
                        "permission-nonblocking-dismiss",
                        "Dismiss",
                        Look::Secondary,
                        true,
                        false,
                        &c,
                    ),
                    "Leave it blocked",
                    "",
                )
                .on_click(cx.listener(|this, _, _, cx| this.resolve(Decision::Deny(None), cx))),
            ),
        );

        div()
            .id("permission-nonblocking")
            .track_focus(&self.docked)
            .debug_selector(|| "permission-nonblocking".into())
            .role(Role::Region)
            .aria_label("Action auto mode blocked")
            .a11y_texts()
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
        let approves = SharedString::from(card.approval_description());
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
            .child(
                said(
                    caps("Permission required", &c),
                    "permission-caps",
                    "PERMISSION REQUIRED",
                )
                .debug_selector(|| "permission-caps".into()),
            );
        if let (Some(q), Some(title)) = (&card.queue_label, &card.queue_title) {
            badges = badges.child(
                hinted(
                    said(
                        pill(q.clone(), h(c.foreground), h(c.border), h(c.panel_2)),
                        "permission-queue-count",
                        q.clone(),
                    )
                    .aria_description(title.clone()),
                    title.clone(),
                )
                .debug_selector(|| "permission-queue-count".into())
                .a11y(),
            );
        }
        if let Some(agent) = &card.agent_badge {
            badges = badges.child(
                said(
                    pill(
                        agent.clone(),
                        h(c.accent),
                        a(c.accent, 30.),
                        a(c.accent, 10.),
                    ),
                    "permission-agent-badge",
                    agent.clone(),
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
                hinted(
                    said(
                        pill(m.text.clone(), fg, border, bg),
                        "permission-mcp-source-badge",
                        m.text.clone(),
                    )
                    .aria_description(MCP_TITLE),
                    MCP_TITLE,
                )
                .debug_selector(|| "permission-mcp-source-badge".into())
                .a11y(),
            );
        }
        let note = |sel: &'static str,
                    title: &'static str,
                    icon_name: &str,
                    fg,
                    border,
                    bg,
                    body: SharedString| {
            hinted(div().id(SharedString::from(format!("{sel}-row"))), title)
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
                .child(
                    said(div().min_w_0().flex_1().child(body.clone()), sel, body)
                        .when(!title.is_empty(), |d| d.aria_description(title))
                        .a11y(),
                )
        };
        let mut head = div().min_w_0().flex_1().child(badges).child(said(
            div()
                .debug_selector(|| "permission-summary".into())
                .mt(px(2.))
                .text_size(px(14.))
                .line_height(px(TEXT_SM_LINE))
                .font_weight(FontWeight::MEDIUM)
                .child(card.summary.clone()),
            "permission-summary",
            card.summary.clone(),
        ));
        if let Some(d) = &card.description {
            // `max-h-32 overflow-y-auto scroll-thin`: its own scroll box.
            head = head.child(
                thin_scroll_y(
                    "permission-description",
                    div()
                        .debug_selector(|| "permission-description".into())
                        .max_h(px(DESCRIPTION_MAX_H))
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(h(c.muted))
                        .child(said(
                            div()
                                .debug_selector(|| "permission-description-text".into())
                                .child(d.clone()),
                            "permission-description-text",
                            d.clone(),
                        )),
                )
                .frame(|f| f.mt(px(4.)))
                .wrap_scroller(move |body, handle| {
                    body.scroll_focus_into_view(handle)
                        .keyboard_scroll(c.accent)
                        .into_any_element()
                }),
            );
        }
        if let Some(t) = card.hook_text() {
            head = head.child(note(
                "permission-hook-reason",
                "A PreToolUse hook answered 'ask' for this call, so Claude Code is asking you",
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
                "Auto mode could not run its safety check for this call, so it is asking you instead of refusing",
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
                "One of Claude Code's safety checks flagged this call, so it is asking you",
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
                "Removing a worktree deletes its folder and branch checkout; uncommitted files and unmerged commits in it can be lost",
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
                SYMLINK_TITLE,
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
                    "",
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
                thin_scroll_y(
                    "permission-input",
                    div()
                        .debug_selector(|| "permission-input".into())
                        .max_h(px(240.))
                        .rounded(px(4.))
                        .bg(h(c.panel_2))
                        .p(px(8.))
                        .font_family(fonts::MONO)
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .child(said(
                            div()
                                .debug_selector(|| "permission-input-text".into())
                                .child(card.input_text.clone()),
                            "permission-input-text",
                            card.input_text.clone(),
                        )),
                )
                .wrap_scroller(move |body, handle| {
                    body.scroll_focus_into_view(handle)
                        .keyboard_scroll(c.accent)
                        .into_any_element()
                }),
            );
        }

        // CC 2.1.328 — cap the card to the window (`max-h-[calc(100dvh-2rem)]
        // w-[min(620px,92vw)]`), keep the answer buttons and deny panel pinned
        // at the bottom (`flex_none`), and let everything above them scroll.
        let vp = window.viewport_size();
        let card_w = f32::from(vp.width * 0.92).min(620.);
        let card_max_h = (vp.height - px(32.)).max(px(0.));
        let mut scroll_body = div()
            .debug_selector(|| "permission-scroll".into())
            .min_h_0()
            .flex_1()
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
                    .child(said(
                        div().min_w_0().child(AUTO_MODE_TIP),
                        "permission-auto-mode-tip",
                        AUTO_MODE_TIP,
                    ))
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
                            .aria_description(approves.clone())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(PermissionAction::SwitchToAutoAndAllow, cx)
                            })),
                        ),
                    ),
            );
        }

        if let Some(rule) = &card.always_rule {
            let amber = tint(&c, "amber-400", "amber-700");
            let (line, fg, code_fg) = match rule {
                AlwaysRule::Narrow(labels) => {
                    (always_narrow_line(labels), h(c.muted), h(c.foreground))
                }
                AlwaysRule::WholeTool(tool) => (always_tool_line(tool), amber, amber),
            };
            let code = HighlightStyle {
                color: Some(code_fg),
                background_color: Some(h(c.panel)),
                ..Default::default()
            };
            let (text, codes) = line;
            // The no-break spaces are its `<code>` parts' padding.
            let line = text.replace('\u{00A0}', "");
            let text = StyledText::new(text)
                .with_highlights(codes.iter().cloned().map(|r| (r, code)))
                .with_font_family_overrides(codes.into_iter().map(|r| (r, fonts::MONO.into())));
            self.always_layout = Some(text.layout().clone());
            scroll_body = scroll_body.child(said(
                div()
                    .debug_selector(|| "permission-always-rule".into())
                    .border_t_1()
                    .border_color(h(c.border))
                    .bg(a(c.panel_2, 50.))
                    .px(px(16.))
                    .pt(px(8.))
                    .text_size(px(11.))
                    .line_height(relative(PAGE_LEADING))
                    .text_color(fg)
                    .child(text),
                "permission-always-rule",
                line,
            ));
        }

        let root = panel(&c, card_w)
            .max_w_auto()
            .max_h(card_max_h)
            .debug_selector(|| "permission-modal".into())
            .on_key_down(cx.listener(Self::scroll_key))
            .child(
                thin_scroll_y("permission-scroll", scroll_body)
                    .handle(self.scroll.clone())
                    .bar_selector("permission-scrollbar")
                    .frame(|f| f.flex().flex_col().flex_1().min_h_0())
                    .wrap_scroller(|body, handle| {
                        body.scroll_focus_into_view(handle).into_any_element()
                    }),
            );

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
                .aria_description(approves.clone())
                .on_click(cx.listener(|this, _, _, cx| this.resolve(Decision::AllowOnce, cx))),
            );
        if !card.hide_always_buttons {
            buttons =
                buttons
                    .child(
                        titled(
                            button(
                                "permission-allow-session",
                                "Always (session)",
                                Look::Secondary,
                                false,
                                false,
                                &c,
                            ),
                            "Allow this tool for the rest of this session",
                            &approves,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.resolve(Decision::AllowAlwaysSession, cx)
                        })),
                    )
                    .child(
                        titled(
                            button(
                                "permission-allow-project",
                                "Always (project)",
                                Look::Secondary,
                                false,
                                false,
                                &c,
                            ),
                            "Save an allow rule to .claude/settings.json",
                            &approves,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.resolve(Decision::AllowAlwaysSave("projectSettings"), cx)
                        })),
                    )
                    .child(
                        titled(
                            button(
                                "permission-allow-user",
                                "Always (user)",
                                Look::Secondary,
                                false,
                                false,
                                &c,
                            ),
                            "Save an allow rule to ~/.claude/settings.json",
                            &approves,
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
                        "Optional feedback for Claude",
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

        let root = root.child(footer).a11y_texts();

        backdrop("permission-backdrop")
            .child(root)
            .into_any_element()
    }
}
