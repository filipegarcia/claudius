//! U22k2d1m1. Inventory source sites without building GPUI.
//! Run cargo run --locked from this directory. The TSV includes wrapped sites
//! as controls. Review candidates in context: this follows receiver chains and
//! FluentBuilder closure tails by method name (without type resolution),
//! not bindings, helper returns, macro expansion or runtime containment.
//! All cfg branches are included except plain #[cfg(test)] modules.
use std::{collections::BTreeMap, fs, path::Path};
use syn::{
    Expr,
    visit::{Visit, visit_expr},
};

#[derive(Default)]
struct Audit {
    wrapped: bool,
    in_field: bool,
    sites: Vec<(usize, String, &'static str)>,
}

impl Audit {
    // Only the final expression supplies the value returned to the builder.
    fn wrapped_block(&mut self, block: &syn::Block) {
        self.wrapped = false;
        if let Some((syn::Stmt::Expr(tail, None), preceding)) = block.stmts.split_last() {
            for stmt in preceding {
                self.visit_stmt(stmt);
            }
            self.wrapped = true;
            self.visit_expr(tail);
        } else {
            self.visit_block(block);
        }
        self.wrapped = true;
    }

    fn record(&mut self, id: &syn::Ident, status: &'static str) {
        self.sites
            .push((id.span().start().line, id.to_string(), status));
    }

    fn status(&self) -> &'static str {
        if self.wrapped { "wrapped" } else { "review" }
    }
}

impl<'ast> Visit<'ast> for Audit {
    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if !module.attrs.iter().any(|a| {
            a.path().is_ident("cfg") && a.parse_args::<syn::Ident>().is_ok_and(|id| id == "test")
        }) {
            syn::visit::visit_item_mod(self, module);
        }
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        let outer = self.wrapped;
        let parent_field = self.in_field;
        match expr {
            Expr::MethodCall(call) => {
                let id = &call.method;
                let method = id.to_string();
                match method.as_str() {
                    "pressable" | "focusable" | "track_focus" => self.record(id, self.status()),
                    "tab_stop" if matches!(call.args.first(), Some(Expr::Lit(l)) if matches!(&l.lit, syn::Lit::Bool(b) if !b.value)) => {
                        self.record(id, "negative")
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
                    | "scroll_focus_into_view" => self.wrapped = true,
                    _ => {}
                }
                self.visit_expr(&call.receiver);
                // The receiver is inside the field, but controls built by
                // event callbacks aren't its children. A nested scroll::field
                // inside a handler can still establish its own wrapper.
                if method.starts_with("on_") || method.starts_with("capture_") {
                    self.in_field = false;
                }
                // FluentBuilder callbacks return the receiver's replacement.
                // Children, event handlers and conditions remain independent.
                let builder = self.wrapped;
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
                        self.wrapped = true;
                        self.visit_expr(&callback.body);
                    } else {
                        self.wrapped = false;
                        self.visit_expr(arg);
                    }
                }
            }
            Expr::Block(b) if outer => self.wrapped_block(&b.block),
            Expr::If(branch) if outer => {
                self.wrapped = false;
                self.visit_expr(&branch.cond);
                self.wrapped_block(&branch.then_branch);
                if let Some((_, other)) = &branch.else_branch {
                    self.visit_expr(other);
                }
            }
            Expr::Match(branch) if outer => {
                self.wrapped = false;
                self.visit_expr(&branch.expr);
                for arm in &branch.arms {
                    self.wrapped = false;
                    self.visit_pat(&arm.pat);
                    if let Some((_, guard)) = &arm.guard {
                        self.visit_expr(guard);
                    }
                    self.wrapped = true;
                    self.visit_expr(&arm.body);
                }
            }
            Expr::Call(call) => {
                self.wrapped = false;
                if let Expr::Path(path) = call.func.as_ref() {
                    let mut names = path.path.segments.iter().rev().map(|s| &s.ident);
                    if let (Some(name), Some(owner)) = (names.next(), names.next()) {
                        if name == "new"
                            && matches!(
                                owner.to_string().as_str(),
                                "Input"
                                    | "Textarea"
                                    | "Slider"
                                    | "Button"
                                    | "Checkbox"
                                    | "Switch"
                                    | "Radio"
                                    | "Select"
                            )
                        {
                            self.record(owner, if self.in_field { "wrapped" } else { "review" });
                        }
                        // scroll::field often wraps a layout div containing the editor.
                        self.in_field |= owner == "scroll" && name == "field";
                        self.wrapped = owner == "A11yExtra" && name == "new";
                    }
                }
                visit_expr(self, expr);
            }
            Expr::Paren(p) => self.visit_expr(&p.expr),
            _ => {
                self.wrapped = false;
                visit_expr(self, expr);
            }
        }
        self.wrapped = outer;
        self.in_field = parent_field;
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
