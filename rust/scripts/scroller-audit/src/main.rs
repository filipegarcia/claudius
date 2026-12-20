//! U22k2d1m1. Inventory source sites without building GPUI.
//! Run cargo run --locked from this directory. The TSV includes wrapped sites
//! as controls. Review candidates in context: this follows receiver chains and
//! FluentBuilder closure tails by method name (without type resolution),
//! plus single-use immutable names within a straight-line block. It does
//! not resolve captures, helper returns, macros or runtime containment.
//! Editor diagnostics on stderr describe direct receiver chains only. A
//! readonly editor can still take focus. Keep its wrapper status in the TSV.
//! Tab stop diagnostics name the enclosing function for false and dynamic
//! arguments. A setter in a conditional builder may run only in some states.
//! All cfg branches are included except plain #[cfg(test)] modules.
use std::{collections::BTreeMap, fs, path::Path};
use syn::{
    Expr,
    visit::{Visit, visit_expr},
};

#[derive(Clone, Copy, Default)]
struct Context {
    wrapped: bool,
    in_field: bool,
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct EditorOptions {
    readonly: Option<&'static str>,
    full_height: bool,
}

#[derive(Default)]
struct Audit {
    function: Option<syn::Ident>,
    stops: Vec<(usize, String, &'static str)>,
    uses: BTreeMap<String, Context>,
    editor: EditorOptions,
    editors: Vec<(usize, EditorOptions)>,
    context: Context,
    sites: Vec<(usize, String, &'static str)>,
}

impl Audit {
    // Walk backwards so a use supplies the context for its initializer.
    // Keep block scopes separate and restore source order for diagnostics.
    fn block(&mut self, block: &syn::Block, tail: Context) {
        let outer = self.context;
        let uses = std::mem::take(&mut self.uses);
        let sites = self.sites.len();
        let editors = self.editors.len();
        for (index, stmt) in block.stmts.iter().rev().enumerate() {
            let start = self.sites.len();
            let editor_start = self.editors.len();
            self.context = Context::default();
            match stmt {
                syn::Stmt::Local(local) => {
                    let mut pat = &local.pat;
                    if let syn::Pat::Type(typed) = pat {
                        pat = &typed.pat;
                    }
                    if let syn::Pat::Ident(binding) = pat
                        && binding.subpat.is_none()
                    {
                        let usage = self.uses.remove(&binding.ident.to_string());
                        if binding.mutability.is_none() && binding.by_ref.is_none() {
                            self.context = usage.unwrap_or_default();
                        }
                    } else {
                        // A destructuring pattern may shadow any earlier name.
                        self.uses.clear();
                    }
                }
                syn::Stmt::Expr(_, None) if index == 0 => self.context = tail,
                _ => {}
            }
            self.visit_stmt(stmt);
            self.sites[start..].reverse();
            self.editors[editor_start..].reverse();
        }
        self.sites[sites..].reverse();
        self.editors[editors..].reverse();
        self.context = outer;
        self.uses = uses;
    }

    fn record(&mut self, id: &syn::Ident, status: &'static str) {
        self.sites
            .push((id.span().start().line, id.to_string(), status));
    }

    fn status(&self) -> &'static str {
        if self.context.wrapped {
            "wrapped"
        } else {
            "review"
        }
    }
}

impl<'ast> Visit<'ast> for Audit {
    fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
        let outer = self.function.replace(f.sig.ident.clone());
        syn::visit::visit_trait_item_fn(self, f);
        self.function = outer;
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        let outer = self.function.replace(f.sig.ident.clone());
        syn::visit::visit_impl_item_fn(self, f);
        self.function = outer;
    }

    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        let outer = self.function.replace(f.sig.ident.clone());
        syn::visit::visit_item_fn(self, f);
        self.function = outer;
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if !module.attrs.iter().any(|a| {
            a.path().is_ident("cfg") && a.parse_args::<syn::Ident>().is_ok_and(|id| id == "test")
        }) {
            syn::visit::visit_item_mod(self, module);
        }
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.block(block, Context::default());
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        let outer = self.context;
        // Parameters and arm patterns may shadow the enclosing bindings.
        let scope = matches!(expr, Expr::Closure(_) | Expr::Match(_))
            .then(|| std::mem::take(&mut self.uses));
        // Walk from the outermost setter inward. Only the receiver can
        // supply this editor, never a setter argument or a nested child.
        let options = std::mem::take(&mut self.editor);
        match expr {
            Expr::Path(path) => {
                if let Some(id) = path.path.get_ident() {
                    self.uses
                        .entry(id.to_string())
                        .and_modify(|usage| *usage = Context::default())
                        .or_insert(outer);
                }
            }
            Expr::MethodCall(call) => {
                let id = &call.method;
                let method = id.to_string();
                match method.as_str() {
                    "pressable" | "focusable" | "track_focus" => self.record(id, self.status()),
                    "tab_stop" => {
                        let mut arg = call.args.first();
                        while let Some(Expr::Paren(p)) = arg {
                            arg = Some(&p.expr);
                        }
                        let status = match arg {
                            Some(Expr::Lit(l)) if matches!(&l.lit, syn::Lit::Bool(b) if b.value) => {
                                None
                            }
                            Some(Expr::Lit(l)) if matches!(&l.lit, syn::Lit::Bool(_)) => {
                                Some("negative")
                            }
                            _ => Some("dynamic"),
                        };
                        if let Some(status) = status {
                            self.record(id, status);
                            let name = self
                                .function
                                .as_ref()
                                .map_or_else(|| "<outside>".into(), ToString::to_string);
                            self.stops.push((id.span().start().line, name, status));
                        }
                    }
                    "keyboard_scroll" => self.record(id, "scroller"),
                    "a11y"
                    | "a11y_live"
                    | "a11y_modal"
                    | "a11y_disabled"
                    | "a11y_busy"
                    | "a11y_invalid"
                    | "a11y_required"
                    | "a11y_url"
                    | "scroll_focus_into_view" => self.context.wrapped = true,
                    _ => {}
                }
                self.editor = options;
                match method.as_str() {
                    "readonly" if options.readonly.is_none() => {
                        self.editor.readonly = Some(match call.args.first() {
                            Some(Expr::Lit(l)) if matches!(&l.lit, syn::Lit::Bool(b) if b.value) => {
                                "true"
                            }
                            Some(Expr::Lit(l)) if matches!(&l.lit, syn::Lit::Bool(_)) => "false",
                            _ => "dynamic",
                        });
                    }
                    "h_full" => self.editor.full_height = true,
                    _ => {}
                }
                self.visit_expr(&call.receiver);
                // The receiver is inside the field, but controls built by
                // event callbacks aren't its children. A nested scroll::field
                // inside a handler can still establish its own wrapper.
                if method.starts_with("on_") || method.starts_with("capture_") {
                    self.context.in_field = false;
                }
                // FluentBuilder callbacks return the receiver's replacement.
                // Children, event handlers and conditions remain independent.
                let builder = self.context.wrapped;
                for (index, arg) in call.args.iter().enumerate() {
                    let returns_builder = match method.as_str() {
                        "map" => index == 0,
                        "when" | "when_some" | "when_none" => index == 1,
                        "when_else" => index == 1 || index == 2,
                        _ => false,
                    };
                    if builder
                        && returns_builder
                        && let Expr::Closure(callback) = arg
                    {
                        self.context.wrapped = true;
                        let uses = std::mem::take(&mut self.uses);
                        self.visit_expr(&callback.body);
                        self.uses = uses;
                    } else {
                        self.context.wrapped = false;
                        self.visit_expr(arg);
                    }
                }
            }
            Expr::Block(b) if outer.wrapped || outer.in_field => self.block(&b.block, outer),
            Expr::If(branch) if outer.wrapped || outer.in_field => {
                self.context = Context::default();
                self.visit_expr(&branch.cond);
                self.context = outer;
                self.block(&branch.then_branch, outer);
                if let Some((_, other)) = &branch.else_branch {
                    self.visit_expr(other);
                }
            }
            Expr::Match(branch) if outer.wrapped || outer.in_field => {
                self.context = Context::default();
                self.visit_expr(&branch.expr);
                for arm in &branch.arms {
                    self.context = Context::default();
                    self.visit_pat(&arm.pat);
                    if let Some((_, guard)) = &arm.guard {
                        self.visit_expr(guard);
                    }
                    self.context = outer;
                    self.visit_expr(&arm.body);
                }
            }
            Expr::Call(call) => {
                self.context.wrapped = false;
                if let Expr::Path(path) = call.func.as_ref() {
                    let mut names = path.path.segments.iter().rev().map(|s| &s.ident);
                    if let (Some(name), Some(owner)) = (names.next(), names.next()) {
                        if name == "new"
                            && matches!(
                                owner.to_string().as_str(),
                                "Input"
                                    | "Editor"
                                    | "Textarea"
                                    | "Slider"
                                    | "Button"
                                    | "Checkbox"
                                    | "Switch"
                                    | "Radio"
                                    | "Select"
                            )
                        {
                            if owner == "Editor" {
                                self.editors.push((owner.span().start().line, options));
                            }
                            self.record(
                                owner,
                                if self.context.in_field {
                                    "wrapped"
                                } else {
                                    "review"
                                },
                            );
                        }
                        // scroll::field often wraps a layout div containing the editor.
                        self.context.in_field |= owner == "scroll" && name == "field";
                        self.context.wrapped = owner == "A11yExtra" && name == "new";
                    }
                }
                visit_expr(self, expr);
            }
            Expr::Paren(p) => {
                self.editor = options;
                self.visit_expr(&p.expr);
            }
            _ => {
                self.context.wrapped = false;
                visit_expr(self, expr);
            }
        }
        if let Some(uses) = scope {
            self.uses = uses;
        }
        self.context = outer;
    }
}

fn scan(path: &Path, files: &mut Vec<std::path::PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            scan(&entry.path(), files)?;
        } else if entry.file_type()?.is_file()
            && entry.path().extension().is_some_and(|ext| ext == "rs")
        {
            files.push(entry.path());
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/crates");
    let mut files = vec![];
    for entry in fs::read_dir(&root)? {
        let src = entry?.path().join("src");
        if src.is_dir() {
            scan(&src, &mut files)?;
        }
    }
    files.sort();
    let mut counts = BTreeMap::new();
    println!("file\tline\tcontrol\tstatus");
    for path in files {
        let file = syn::parse_file(&fs::read_to_string(&path)?)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut audit = Audit::default();
        audit.visit_file(&file);
        audit.stops.sort();
        for (line, name, status) in audit.stops {
            eprintln!(
                "{}:{line} {name} tab_stop {status}",
                path.strip_prefix(&root)?.display()
            );
        }
        for (line, options) in audit.editors {
            eprintln!(
                "{}:{line} Editor readonly={} h_full={}",
                path.strip_prefix(&root)?.display(),
                options.readonly.unwrap_or("unset"),
                options.full_height
            );
        }
        audit.sites.sort();
        for (line, kind, status) in audit.sites {
            println!(
                "{}\t{line}\t{kind}\t{status}",
                path.strip_prefix(&root)?.display()
            );
            *counts.entry((kind, status)).or_insert(0) += 1;
        }
    }
    for ((kind, status), count) in counts {
        eprintln!("{kind} {status} {count}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn statuses(source: &str) -> Vec<&'static str> {
        let mut audit = Audit::default();
        audit.visit_file(&syn::parse_file(source).unwrap());
        audit.sites.into_iter().map(|s| s.2).collect()
    }
    #[test]
    fn tab_stop_arguments_preserve_literal_and_runtime_distinctions() {
        assert_eq!(
            statuses(
                "fn f(){ a.tab_stop((true)); b.tab_stop(((false)));
            c.tab_stop(enabled); d.track_focus(&send.clone().tab_stop(!off));
            e.tab_stop(can_focus()); }"
            ),
            ["negative", "dynamic", "review", "dynamic", "dynamic"]
        );
    }

    #[test]
    fn tab_stop_helpers_include_trait_defaults_and_restore_nested_scopes() {
        let mut audit = Audit::default();
        audit.visit_file(
            &syn::parse_file(
                "trait Control {
            fn held(self, enabled: bool) { self.tab_stop(enabled); }
        }
        impl Finish for Button {
            fn control(self) {
                self.when(off, |d| d.tab_stop(false));
                fn nested() { b.tab_stop(active); }
            }
        }",
            )
            .unwrap(),
        );
        audit.stops.sort();
        assert_eq!(
            audit.stops,
            [
                (2, "held".into(), "dynamic"),
                (6, "control".into(), "negative"),
                (7, "nested".into(), "dynamic"),
            ]
        );
    }

    #[test]
    fn local_wrappers_follow_receivers_and_layout_children() {
        assert_eq!(
            statuses(
                "fn f(){
            let field = div().child(Input::new(i));
            let alias = field;
            body.child(scroll::field(alias));
            let button = d.pressable().child(b.pressable());
            button.a11y();
        }"
            ),
            ["wrapped", "wrapped", "review"]
        );
    }

    #[test]
    fn ambiguous_mutable_and_shadowed_names_stay_local() {
        assert_eq!(
            statuses(
                "fn f(){
            let a = Input::new(i); use_again(a); scroll::field(a);
            let mut b = Input::new(i); scroll::field(b);
            let c = Input::new(i); let c = Input::new(j); scroll::field(c);
            let d = Input::new(i); { scroll::field(d); }
            let e = Input::new(i); run(|e| scroll::field(e));
        }"
            ),
            ["review", "review", "review", "wrapped", "review", "review"]
        );
    }

    #[test]
    fn wrappers_do_not_cross_children_or_siblings() {
        assert_eq!(
            statuses(
                "fn f(){ d.pressable().child(b.pressable()).a11y_disabled(true); c.pressable(); }"
            ),
            ["wrapped", "review", "review"]
        );
    }
    #[test]
    fn conditional_wrappers_follow_only_returned_values() {
        assert_eq!(
            statuses(
                "fn f(){
            d.map(|d| {
                let child = c.pressable();
                if test.pressable() { d.pressable().child(child) }
                else { d.pressable().child(x.pressable()) }
            }).a11y_disabled(false);
        }"
            ),
            ["review", "review", "wrapped", "wrapped", "review"]
        );
    }
    #[test]
    fn builder_callbacks_exclude_conditions_handlers_and_unwrapped_chains() {
        assert_eq!(
            statuses(
                "fn f(){
            d.when(flag.pressable(), |d| { d.pressable() })
             .when_else(ok, |d| d.pressable(), |d| d.track_focus(h))
             .when_some(value, |d, v| d.pressable().child(v.pressable()))
             .when_none(&value, |d| d.pressable())
             .on_click(|_| x.pressable()).a11y();
            d.when(ok, |d| d.pressable());
        }"
            ),
            [
                "review", "wrapped", "wrapped", "wrapped", "wrapped", "review", "wrapped",
                "review", "review"
            ]
        );
    }
    #[test]
    fn match_wrappers_exclude_scrutinees_guards_and_non_tail_statements() {
        assert_eq!(
            statuses(
                "fn f(){
                d.map(|d| match mode.pressable() {
                    A => d.track_focus(h),
                    B if guard.pressable() => {
                        let child = c.pressable();
                        d.pressable().child(child)
                    }
                    _ => d.pressable().child(x.pressable()),
                }).a11y();
            }"
            ),
            [
                "review", "wrapped", "review", "review", "wrapped", "wrapped", "review"
            ]
        );
    }
    #[test]
    fn nested_matches_inherit_only_their_own_receiver_wrapper() {
        assert_eq!(
            statuses(
                "fn f(){
                (match mode {
                    A => match kind { X => d.pressable(), _ => d.track_focus(h) },
                    _ => d.child(match kind { X => c.pressable(), _ => c.pressable().a11y() }),
                }).a11y();
                match mode { A => d.pressable(), _ => d.focusable() }
            }"
            ),
            [
                "wrapped", "wrapped", "review", "wrapped", "review", "review"
            ]
        );
    }
    #[test]
    fn field_handlers_do_not_inherit_the_rendered_field() {
        assert_eq!(
            statuses(
                "fn f(){
                scroll::field(Input::new(s)
                    .on_click(move |_| Textarea::new(t))
                    .on_key_down(cx.listener(|_, _| {
                        scroll::field(Slider::new(s));
                        Input::new(other)
                    }))
                    .child(Input::new(next)));
            }"
            ),
            ["wrapped", "review", "wrapped", "review", "wrapped"]
        );
    }
    #[test]
    fn field_builders_keep_children_across_nested_handlers() {
        assert_eq!(
            statuses(
                "fn f(){
                scroll::field(div()
                    .when(ok, |d| d.child(Input::new(s).capture_key_down(|_| Input::new(other))))
                    .children(items.map(|i| Textarea::new(i))));
            }"
            ),
            ["wrapped", "review", "wrapped"]
        );
    }
    #[test]
    fn only_field_results_inherit_the_wrapper() {
        assert_eq!(
            statuses(
                "fn f(){
                scroll::field({
                    let setup = Input::new(s);
                    if Editor::new(s).ready() { Editor::new(s) }
                    else { Textarea::new(t); Input::new(s) }
                });
                Editor::new(s);
            }"
            ),
            ["review", "review", "wrapped", "review", "wrapped", "review"]
        );
    }

    #[test]
    fn field_match_keeps_control_and_field_wrappers_independent() {
        assert_eq!(
            statuses(
                "fn f(){
                scroll::field(match Input::new(s).mode() {
                    A if Textarea::new(t).ready() => div().pressable().child(Editor::new(s)),
                    _ => { scroll::field(Input::new(s)); Editor::new(t) }
                });
            }"
            ),
            [
                "review", "review", "review", "wrapped", "wrapped", "wrapped"
            ]
        );
    }

    fn editors(source: &str) -> Vec<(Option<&'static str>, bool)> {
        let mut audit = Audit::default();
        audit.visit_file(&syn::parse_file(source).unwrap());
        audit
            .editors
            .into_iter()
            .map(|(_, o)| (o.readonly, o.full_height))
            .collect()
    }

    #[test]
    fn editor_modes_survive_conversion_and_parentheses() {
        assert_eq!(
            editors(
                "fn f(){
            (Editor::new(e).readonly(read_only)).bordered(false).h_full().into_any_element();
            Editor::new(e).readonly(true).readonly(false);
            Editor::new(e).readonly(true);
        }"
            ),
            [
                (Some("dynamic"), true),
                (Some("false"), false),
                (Some("true"), false)
            ]
        );
    }

    #[test]
    fn editor_options_do_not_cross_children_or_arguments() {
        assert_eq!(
            editors(
                "fn f(){
            div().child(Editor::new(e)).h_full();
            Editor::new(e).readonly(Editor::new(t).ready()).h_full();
            Editor::new(e);
        }"
            ),
            [
                (None, false),
                (Some("dynamic"), true),
                (None, false),
                (None, false)
            ]
        );
    }

    #[test]
    fn fields_and_negative_stops() {
        assert_eq!(
            statuses(
                "fn f(){ scroll::field(div().child(compact::line(Input::new(s)).label(x))); Textarea::new(t); scroll::field(Slider::new(s)); b.tab_stop(false); c.tab_stop(true); }"
            ),
            ["wrapped", "review", "wrapped", "negative"]
        );
    }
    #[test]
    fn ignore_comments_strings_and_test_modules() {
        assert_eq!(
            statuses(
                r#"#[cfg(test)] mod tests { fn f(){ d.pressable(); } }
            fn f(){ /* b.tab_stop(false) */ let _ = "Input::new()"; d.keyboard_scroll(r); }"#
            ),
            ["scroller"]
        );
    }
}
