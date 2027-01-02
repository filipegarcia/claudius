//! A code block's frame (GF06), `components/chat/CodeBlock.tsx`: the
//! language and Copy over every block, Execute on a reply's `!` shell
//! block, and the last run's output under it.
//!
//! The password form is in the flow under the block, where the TS puts it
//! over the block and cuts it off at a short one's edges.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::{A11yExt as _, CodePart, Pressable as _, Role as AxRole, code_part};
use claudius_agent::js;
use claudius_gpui_theme::thin_scroll::thin_scroll_y;
use claudius_gpui_theme::{code, fonts};
use gpui_kit::base::text::CodeBlock;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, WeakEntity, Window, div, px,
    relative,
};

use super::{Colors, TranscriptView, a, h, hex, icon, spinning_icon, step, tip};
use crate::bang::{self, RunResult};
use crate::markdown::CodeFrame;
use crate::message_actions::COPIED_MS;
use crate::source::NO_TRANSPORT;

/// A block, by its text's key and where its fence starts there.
type BlockKey = (String, usize);

/// The blocks' own state (`useState` in `CodeBlock`).
#[derive(Default)]
pub(super) struct CodeBlocks {
    /// "Copied", each with its 1.5 s timer.
    copied: HashMap<BlockKey, Task<()>>,
    runs: HashMap<BlockKey, Run>,
    sudo: Option<Sudo>,
}

#[derive(Clone)]
struct Run {
    running: bool,
    last: Option<Arc<RunResult>>,
    open: bool,
}

/// The open password form.
struct Sudo {
    block: BlockKey,
    command: String,
    input: Entity<InputState>,
    _sub: Subscription,
}

/// One text's blocks as they are drawn this frame.
struct Drawn {
    view: WeakEntity<TranscriptView>,
    key: String,
    c: Colors,
    text_px: f32,
    execute: bool,
    session: bool,
    copied: Vec<usize>,
    runs: HashMap<usize, Run>,
    sudo: Option<(usize, String, Entity<InputState>)>,
}

/// The text's key whether it is folded or whole.
fn text_key(key: &str) -> &str {
    key.strip_prefix("fold:").unwrap_or(key)
}

impl TranscriptView {
    /// The frame of the code blocks in the markdown `key`; `execute`:
    /// `allowExecute`.
    pub(super) fn code_frame(
        &mut self,
        key: &str,
        text_px: f32,
        execute: bool,
        cx: &mut Context<Self>,
    ) -> CodeFrame {
        let key = text_key(key).to_owned();
        let state = &self.code;
        let drawn = Drawn {
            view: cx.entity().downgrade(),
            c: Colors::of(self.theme),
            text_px,
            execute,
            session: self.acts.session.is_some(),
            copied: (state.copied.keys())
                .filter(|(k, _)| *k == key)
                .map(|(_, at)| *at)
                .collect(),
            runs: (state.runs.iter())
                .filter(|((k, _), _)| *k == key)
                .map(|((_, at), run)| (*at, run.clone()))
                .collect(),
            sudo: (state.sudo.as_ref())
                .filter(|s| s.block.0 == key)
                .map(|s| (s.block.1, s.command.clone(), s.input.clone())),
            key,
        };
        Box::new(move |block, body, window, cx| {
            let sudo_focused = drawn
                .sudo
                .as_ref()
                .is_some_and(|(.., input)| input.read(cx).focus_handle(cx).is_focused(window));
            drawn.frame(block, body, sudo_focused)
        })
    }

    fn copy_code(&mut self, block: BlockKey, code: SharedString, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(code.to_string()));
        let key = block.clone();
        let done = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(COPIED_MS))
                .await;
            let _ = this.update(cx, |v, cx| {
                v.code.copied.remove(&key);
                cx.notify();
            });
        });
        self.code.copied.insert(block, done);
        cx.notify();
    }

    /// `onExecuteClick`.
    fn execute_code(
        &mut self,
        block: BlockKey,
        command: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.code.runs.get(&block).is_some_and(|r| r.running) {
            return;
        }
        if !bang::command_needs_sudo(&command) {
            self.run_code(block, &command, None, cx);
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Password")
        });
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| match ev {
            InputEvent::PressEnter { .. } => this.submit_code_sudo(cx),
            _ => cx.notify(),
        });
        window.focus(&input.read(cx).focus_handle(cx), cx);
        self.code.sudo = Some(Sudo {
            block,
            command,
            input,
            _sub: sub,
        });
        cx.notify();
    }

    /// The form's Run: the password leaves the view with this request.
    fn submit_code_sudo(&mut self, cx: &mut Context<Self>) {
        let Some(sudo) = &self.code.sudo else { return };
        let password = sudo.input.read(cx).value();
        if password.is_empty() {
            return;
        }
        let sudo = self.code.sudo.take().expect("the form is open");
        self.run_code(sudo.block, &sudo.command, Some(&password), cx);
    }

    fn cancel_code_sudo(&mut self, cx: &mut Context<Self>) {
        self.code.sudo = None;
        cx.notify();
    }

    /// `run`, on the session this view shows.
    fn run_code(
        &mut self,
        block: BlockKey,
        command: &str,
        password: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.acts.session.clone() else {
            return;
        };
        let run = self.code.runs.entry(block.clone()).or_insert(Run {
            running: false,
            last: None,
            open: true,
        });
        if run.running {
            return;
        }
        run.running = true;
        let rx = (self.source).bash(bang::bash_request(&session, command, password));
        cx.spawn(async move |this, cx| {
            let failed = || claudius_client::effect::FetchOutcome::Failed(NO_TRANSPORT.into());
            let outcome = match rx {
                Some(rx) => rx.await.unwrap_or_else(|_| failed()),
                None => failed(),
            };
            let last = Some(Arc::new(bang::bash_result(&outcome)));
            let _ = this.update(cx, |v, cx| {
                v.code.runs.insert(
                    block,
                    Run {
                        running: false,
                        last,
                        open: true,
                    },
                );
                v.list.remeasure();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn toggle_code_result(&mut self, block: &BlockKey, cx: &mut Context<Self>) {
        if let Some(run) = self.code.runs.get_mut(block) {
            run.open = !run.open;
            cx.notify();
        }
    }
}

impl Drawn {
    fn frame(&self, block: &CodeBlock, body: AnyElement, sudo_focused: bool) -> AnyElement {
        let c = &self.c;
        let at = block.span.map_or(0, |s| s.start);
        let key: BlockKey = (self.key.clone(), at);
        let lang = block.lang().filter(|l| !l.is_empty());
        let run = self.runs.get(&at);
        let running = run.is_some_and(|r| r.running);
        let code = block.code();
        let command = (self.execute)
            .then(|| bang::executable(lang.as_deref(), &code).map(str::to_owned))
            .flatten();
        // `text-[0.71em]`, the icons `1.2em` of it.
        let size = self.text_px * 0.71;
        let button = |id: &'static str, icon_name: &str, label: &'static str, color| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(4.))
                .px(px(6.))
                .py(px(2.))
                .text_color(color)
                .hover(|s| s.bg(h(c.panel)))
                .children(if icon_name == "Hourglass" {
                    // CodeBlock.tsx:161: `animate-spin` while it runs.
                    Some(spinning_icon(
                        icon_name,
                        size * 1.2,
                        color,
                        "codeblock-spin",
                        "codeblock-spin",
                    ))
                } else {
                    icon(icon_name, size * 1.2, color).map(IntoElement::into_any_element)
                })
                .child(label.to_uppercase())
        };
        let execute = command.map(|command| {
            let disabled = !self.session || running;
            let (icon_name, label) = match running {
                true => ("Hourglass", "Running"),
                false => ("Play", "Execute"),
            };
            let title = if !self.session {
                "Open a session to execute"
            } else if bang::command_needs_sudo(&command) {
                "Run with sudo \u{2014} you'll be asked for a password"
            } else {
                "Run this command in the session's shell"
            };
            let (view, key) = (self.view.clone(), key.clone());
            button("codeblock-execute", icon_name, label, h(step("amber-300")))
                .map(|d| match disabled {
                    true => d.opacity(0.4),
                    false => d.cursor_pointer(),
                })
                .tooltip(tip(title.into()))
                .aria_description(title)
                .clickable_or_disabled(disabled, AxRole::Button, label, c.accent, {
                    move |_, window, cx| {
                        let (key, command) = (key.clone(), command.clone());
                        let _ = view.update(cx, |v, cx| v.execute_code(key, command, window, cx));
                    }
                })
        });
        let copied = self.copied.contains(&at);
        let copy = {
            let (view, key) = (self.view.clone(), key.clone());
            let (icon_name, label) = match copied {
                true => ("Check", "Copied"),
                false => ("Copy", "Copy"),
            };
            button("codeblock-copy", icon_name, label, h(c.muted))
                .cursor_pointer()
                .pressable(AxRole::Button, label, c.accent)
                .on_click(move |_, _, cx| {
                    let (key, code) = (key.clone(), code.clone());
                    let _ = view.update(cx, |v, cx| v.copy_code(key, code, cx));
                })
                .a11y()
        };
        let label = lang.unwrap_or_else(|| "text".into());
        let header = div()
            .flex()
            .min_h(px(28.))
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(h(c.border))
            .bg(h(c.panel_2))
            .px(px(8.))
            .py(px(2.))
            .font_family(fonts::SANS)
            .text_size(px(size))
            .text_color(h(c.muted))
            .child(
                div()
                    .debug_selector(|| "codeblock-lang".into())
                    .child(label.to_uppercase()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .children(execute)
                    .child(copy),
            );
        let result = run
            .and_then(|r| Some((r.last.clone()?, r.open)))
            .map(|(last, open)| self.result(&key, &last, open));
        let sudo = (self.sudo.as_ref())
            .filter(|(b, ..)| *b == at)
            .map(|(_, command, input)| self.sudo_form(command, input, sudo_focused));
        let under: Vec<AnyElement> = result.into_iter().chain(sudo).collect();
        div()
            .debug_selector(|| "codeblock".into())
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(hex(code::CODE_BLOCK_BACKGROUND)))
            .flex()
            .flex_col()
            .child(code_part(("codeblock-head", at), CodePart::Header, header))
            .child(body)
            .children((!under.is_empty()).then(|| {
                let under = div().w_full().flex().flex_col().children(under);
                code_part(("codeblock-foot", at), CodePart::Footer, under)
            }))
            .into_any_element()
    }

    /// `ExecutionResult`.
    fn result(&self, key: &BlockKey, r: &RunResult, open: bool) -> AnyElement {
        let c = &self.c;
        let size = self.text_px * 0.85;
        let head = size * 0.84;
        let red = h(step("red-400"));
        let exit = format!("exit {}", js::number_to_string(r.exit_code));
        let (view, block) = (self.view.clone(), key.clone());
        let text = |t: &str, color| {
            div()
                .whitespace_normal()
                .text_color(color)
                .child(t.to_owned())
        };
        div()
            .debug_selector(|| "codeblock-execute-result".into())
            .border_t_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 40.))
            .text_size(px(size))
            .child(
                div()
                    .id("codeblock-execute-toggle")
                    .debug_selector(|| "codeblock-execute-toggle".into())
                    .flex()
                    .w_full()
                    .items_center()
                    .gap(px(4.))
                    .px(px(8.))
                    .py(px(4.))
                    .font_family(fonts::SANS)
                    .text_size(px(head))
                    .text_color(h(c.muted))
                    .cursor_pointer()
                    .hover(|s| s.bg(h(c.panel)))
                    .children(icon(
                        if open { "ChevronDown" } else { "ChevronRight" },
                        head * 1.2,
                        h(c.muted),
                    ))
                    .child(
                        div()
                            .text_color(match r.success() {
                                true => h(step("emerald-400")),
                                false => red,
                            })
                            .child(exit.to_uppercase()),
                    )
                    .children(
                        r.timed_out
                            .then(|| div().text_color(red).child("\u{b7} TIMED OUT")),
                    )
                    .children(r.truncated.then(|| {
                        div()
                            .text_color(h(step("amber-400")))
                            .child("\u{b7} TRUNCATED")
                    }))
                    .pressable(AxRole::Button, exit, c.accent)
                    .disclosure(open)
                    .on_click(move |_, _, cx| {
                        let _ = view.update(cx, |v, cx| v.toggle_code_result(&block, cx));
                    })
                    .a11y(),
            )
            .when(open, |d| {
                d.child(thin_scroll_y(
                    "codeblock-execute-output",
                    div()
                        .max_h(px(256.))
                        .px(px(8.))
                        .pb(px(8.))
                        .font_family(fonts::MONO)
                        .line_height(relative(1.5))
                        .when(!r.stdout.is_empty(), |d| {
                            d.child(text(&r.stdout, h(c.foreground)))
                        })
                        .when(!r.stderr.is_empty(), |d| d.child(text(&r.stderr, red)))
                        .when(r.stdout.is_empty() && r.stderr.is_empty(), |d| {
                            d.child(text("(no output)", h(c.muted)).italic())
                        }),
                ))
            })
            .into_any_element()
    }

    /// `InlineSudoModal`'s form.
    fn sudo_form(&self, command: &str, input: &Entity<InputState>, focused: bool) -> AnyElement {
        let c = &self.c;
        let units: Vec<u16> = command.encode_utf16().collect();
        let command = match units.len() > 200 {
            true => format!("{}\u{2026}", String::from_utf16_lossy(&units[..200])),
            false => command.to_owned(),
        };
        let on = |f: fn(&mut TranscriptView, &mut Context<TranscriptView>)| {
            let view = self.view.clone();
            move |cx: &mut gpui_kit::App| {
                let _ = view.update(cx, f);
            }
        };
        let (escape, cancel, run) = (
            on(TranscriptView::cancel_code_sudo),
            on(TranscriptView::cancel_code_sudo),
            on(TranscriptView::submit_code_sudo),
        );
        let button = |id: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .rounded(px(6.))
                .px(px(12.))
                .py(px(4.))
                .text_size(px(14.))
                .cursor_pointer()
        };
        div()
            .id("codeblock-sudo-modal")
            .debug_selector(|| "codeblock-sudo-modal".into())
            .role(AxRole::Dialog)
            .aria_label("Run with sudo")
            .capture_key_down(move |ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" && !ev.keystroke.modifiers.modified() {
                    cx.stop_propagation();
                    escape(cx);
                }
            })
            .border_t_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .font_family(fonts::SANS)
            .text_color(h(c.foreground))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Run with sudo"),
            )
            .child(thin_scroll_y(
                "codeblock-sudo-command",
                div()
                    .max_h(px(64.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel_2))
                    .px(px(8.))
                    .py(px(4.))
                    .font_family(fonts::MONO)
                    .text_size(px(11.))
                    .child(command),
            ))
            .child(
                div()
                    .debug_selector(|| "codeblock-sudo-password".into())
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(if focused { c.accent } else { c.border }))
                    .bg(h(c.panel_2))
                    .child(
                        Input::new(input)
                            .appearance(false)
                            .px(px(8.))
                            .py(px(6.))
                            .font_family(fonts::MONO)
                            .text_size(px(14.))
                            .aria_label("Password"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        button("codeblock-sudo-cancel")
                            .text_color(h(c.muted))
                            .child("Cancel")
                            .pressable(AxRole::Button, "Cancel", c.accent)
                            .on_click(move |_, _, cx| cancel(cx))
                            .a11y(),
                    )
                    .child(
                        button("codeblock-sudo-run")
                            .border_1()
                            .border_color(a(step("amber-500"), 40.))
                            .bg(a(step("amber-500"), 15.))
                            .text_color(h(step("amber-300")))
                            .child("Run")
                            .pressable(AxRole::Button, "Run", c.accent)
                            .on_click(move |_, _, cx| run(cx))
                            .a11y(),
                    ),
            )
            .into_any_element()
    }
}
