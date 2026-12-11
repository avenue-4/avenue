//! Entry point called after `main`. It creates the framework and application objects, then runs the framework's main loop.

use crate::thread_state::THREAD_STATE;
/// Creates the framework and the application (named "`SimCity` 4"), registers both as globals, and runs the framework's `main` with the command line and install flag. The `Rc` handles the reference count.
/// If resource setup failed (the flag is set when `SetupResources` fails), shows the resource error for the stored language after `main` returns.
/// Returns `main`'s result.
pub fn app_start(command_line: &[String], is_install: bool) -> i32 {
    let fw = av_base::Framework::new();
    let app = crate::app::Application::new("SimCity 4");
    fw.set_application(app.clone());
    let r = fw.main(command_line, is_install);
    let (failed, language) = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.resource_error));
    if failed {
        // Shows the resource-error dialog for the given language.
        ::av_lib::utility::display_resource_error(language, &|text, flag| {
            crate::platform::mac_tools_message_box_a(text, flag);
        });
    }
    r
}
