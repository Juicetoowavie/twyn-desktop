// The native window and its embedded WebKit widget have separate focus.
// Only an explicit click in the composer asks for both.
#[tauri::command]
pub fn focus_composer(webview: tauri::Webview) -> Result<(), String> {
    let window = webview.window();
    if !window.is_focused().map_err(|e| e.to_string())? {
        window.set_focus().map_err(|e| e.to_string())?;
    }
    webview.set_focus().map_err(|e| e.to_string())
}
