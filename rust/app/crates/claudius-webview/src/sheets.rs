//! A page's questions as AppKit sheets on its own window, so the app's other windows stay
//! usable (GF852, GF869). Nothing in the tests or the examples shows one: they check what
//! [`dialog`] and [`chooser`] build, and answer through a stand-in for [`Sheets`].

use std::cell::Cell;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly as _};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSControlStateValueOn, NSModalResponse, NSModalResponseOK,
    NSOpenPanel, NSTextField, NSWindow,
};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString, NSTimer};
use objc2_uniform_type_identifiers::UTType;

use crate::dialogs::{Answer, Kind, Question};
use crate::page_ui::{Chosen, Done, Files, Sheets, TakeDown, lossy};

/// The [`Sheets`] the app uses.
pub struct AppKit;

impl Sheets for AppKit {
    fn ask(
        &self,
        question: &Question,
        offer_silence: bool,
        window: &NSWindow,
        done: Done<Answer>,
    ) -> TakeDown {
        let (alert, field) = dialog(question, offer_silence, window.mtm());
        let sheet = alert.window();
        let (shown, done) = (alert.clone(), Cell::new(Some(done)));
        let ended = RcBlock::new(move |code: NSModalResponse| {
            let Some(done) = done.take() else { return };
            let silence = shown.showsSuppressionButton()
                && shown
                    .suppressionButton()
                    .is_some_and(|b| b.state() == NSControlStateValueOn);
            done(Answer {
                // Anything else is Cancel, or a sheet that was ended for the user.
                ok: code == NSAlertFirstButtonReturn,
                text: field
                    .as_ref()
                    .map(|f| lossy(&f.stringValue()))
                    .unwrap_or_default(),
                silence,
            });
        });
        alert.beginSheetModalForWindow_completionHandler(window, Some(&ended));
        take_down(sheet)
    }

    fn choose(&self, files: &Files, window: &NSWindow, done: Done<Chosen>) -> TakeDown {
        let panel = chooser(files, window.mtm());
        let (shown, done) = (panel.clone(), Cell::new(Some(done)));
        let ended = RcBlock::new(move |code: NSModalResponse| {
            if let Some(done) = done.take() {
                done((code == NSModalResponseOK).then(|| shown.URLs()));
            }
        });
        panel.beginSheetModalForWindow_completionHandler(window, &ended);
        take_down(Retained::into_super(Retained::into_super(
            Retained::into_super(panel),
        )))
    }
}

/// The open panel for `files`. It never holds up quitting the app: AppKit's own default.
#[doc(hidden)]
pub fn chooser(files: &Files, mtm: MainThreadMarker) -> Retained<NSOpenPanel> {
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseFiles(true);
    panel.setCanChooseDirectories(files.folders);
    panel.setAllowsMultipleSelection(files.multiple);
    let types: Vec<_> = files
        .extensions
        .iter()
        .filter_map(|e| UTType::typeWithFilenameExtension(&NSString::from_str(e)))
        .collect();
    if !types.is_empty() {
        panel.setAllowedContentTypes(&NSArray::from_retained_slice(&types));
    }
    panel
}

/// The alert for `question`, and a prompt's text field.
#[doc(hidden)]
pub fn dialog(
    question: &Question,
    offer_silence: bool,
    mtm: MainThreadMarker,
) -> (Retained<NSAlert>, Option<Retained<NSTextField>>) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&question.title));
    alert.setInformativeText(&NSString::from_str(&question.message));
    // The first button answers to Return, one titled "Cancel" to Escape.
    alert.addButtonWithTitle(&NSString::from_str("OK"));
    if question.kind != Kind::Alert {
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
    }
    if offer_silence {
        alert.setShowsSuppressionButton(true);
        if let Some(button) = alert.suppressionButton() {
            button.setTitle(&NSString::from_str(
                "Don't show more messages from pages in this window",
            ));
        }
    }
    let field = match &question.kind {
        Kind::Prompt(text) => {
            let field = NSTextField::textFieldWithString(&NSString::from_str(text), mtm);
            field.setFrame(NSRect::new(NSPoint::new(0., 0.), NSSize::new(230., 24.)));
            alert.setAccessoryView(Some(&field));
            Some(field)
        }
        _ => None,
    };
    let sheet = alert.window();
    // A page's question never holds up quitting the app, logging out or an update.
    sheet.setPreventsApplicationTerminationWhenModal(false);
    if let Some(field) = &field {
        alert.layout();
        sheet.setInitialFirstResponder(Some(field));
    }
    (alert, field)
}

/// Ends `sheet` from the run loop: its window gets the keyboard back, which GPUI answers
/// with a frame, and the caller may be inside a GPUI update. The window may be gone by
/// then.
fn take_down(sheet: Retained<NSWindow>) -> TakeDown {
    Box::new(move || {
        let end = RcBlock::new(move |_: NonNull<NSTimer>| {
            if let Some(window) = sheet.sheetParent() {
                window.endSheet(&sheet);
            }
            sheet.orderOut(None);
        });
        // SAFETY: made and fired on the main thread, so the block never leaves it.
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(0., false, &end) };
    })
}
