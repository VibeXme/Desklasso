//! Android's clipboard and gallery, through tools/VmaxPhone.kt.

use crate::android_jni::{AppClass, app_class};
use jni::objects::{JString, JValue};
use tauri::Manager;

pub struct Phone(AppClass);

impl Phone {
    pub async fn new(app: &tauri::AppHandle) -> Result<Self, String> {
        let window = app.get_webview_window("main").ok_or("Desklasso has no window")?;
        Ok(Self(app_class(&window, "com.vmax.app.VmaxPhone").await?))
    }

    /// Changes with every copy; `None` while Android hides the clipboard.
    pub fn clipboard_stamp(&self) -> Option<i64> {
        let activity = JValue::Object(self.0.activity.as_obj());
        self.0
            .call(|env, class| env.call_static_method(class, "clipboardStamp", "(Landroid/app/Activity;)J", &[activity])?.j())
            .ok()
            .filter(|stamp| *stamp != 0)
    }

    pub fn copied_text(&self) -> Option<String> {
        let activity = JValue::Object(self.0.activity.as_obj());
        self.0
            .call(|env, class| {
                let text = env.call_static_method(class, "readClipboard", "(Landroid/app/Activity;)Ljava/lang/String;", &[activity])?.l()?;
                if text.is_null() {
                    return Ok(None);
                }
                let text = JString::from(text);
                let text = env.get_string(&text)?;
                Ok(Some(String::from(text)))
            })
            .ok()
            .flatten()
    }

    pub fn copy(&self, text: &str) -> Result<(), String> {
        self.0.call(|env, class| {
            let text = env.new_string(text)?;
            let activity = JValue::Object(self.0.activity.as_obj());
            env.call_static_method(class, "writeClipboard", "(Landroid/app/Activity;Ljava/lang/String;)V", &[activity, JValue::Object(&text)])?;
            Ok(())
        })
    }

    /// Moves a file to the gallery. False when it stays in the app's own folder.
    pub fn to_gallery(&self, path: &std::path::Path, mime: &str) -> bool {
        self.0
            .call(|env, class| {
                let path = env.new_string(path.to_string_lossy())?;
                let mime = env.new_string(mime)?;
                let activity = JValue::Object(self.0.activity.as_obj());
                env.call_static_method(
                    class,
                    "toGallery",
                    "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;)Z",
                    &[activity, JValue::Object(&path), JValue::Object(&mime)],
                )?
                .z()
            })
            .unwrap_or(false)
    }
}
