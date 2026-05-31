use anyhow::Result;
use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyEvent, GlobalHotKeyManager,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CaptureAction {
    FullScreen,
    Region,
    Window,
    ActiveMonitor,
    ScrollingCapture,
    OpenLastCapture,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotkeyBinding {
    pub action: CaptureAction,
    pub modifiers: Vec<String>,
    pub key: String,
}

pub struct HotkeyManager {
    _manager: GlobalHotKeyManager,
    id_to_action: HashMap<u32, CaptureAction>,
    receiver: mpsc::Receiver<CaptureAction>,
}

impl HotkeyManager {
    pub fn new(bindings: &[HotkeyBinding]) -> Result<Self> {
        let manager = GlobalHotKeyManager::new()
            .map_err(|e| anyhow::anyhow!("Failed to create hotkey manager: {e}"))?;

        let (tx, rx) = mpsc::channel();
        let mut id_to_action = HashMap::new();

        for binding in bindings {
            let hotkey = match parse_hotkey(binding) {
                Ok(h) => h,
                Err(e) => {
                    tracing::warn!("Skipping invalid hotkey {:?}: {e}", format_binding(binding));
                    continue;
                }
            };

            let id = hotkey.id();

            match manager.register(hotkey) {
                Ok(()) => {
                    id_to_action.insert(id, binding.action);
                    tracing::info!(
                        "Registered hotkey: {} → {:?}",
                        format_binding(binding),
                        binding.action
                    );
                }
                Err(e) => {
                    tracing::warn!(
                        "Hotkey {} already taken by another app (skipping {:?}): {e}",
                        format_binding(binding),
                        binding.action
                    );
                }
            }
        }

        let action_map = id_to_action.clone();
        std::thread::spawn(move || {
            let receiver = GlobalHotKeyEvent::receiver();
            loop {
                if let Ok(event) = receiver.recv() {
                    if let Some(action) = action_map.get(&event.id()) {
                        let _ = tx.send(*action);
                    }
                }
            }
        });

        Ok(Self {
            _manager: manager,
            id_to_action,
            receiver: rx,
        })
    }

    pub fn recv(&self) -> Option<CaptureAction> {
        self.receiver.recv().ok()
    }

    pub fn try_recv(&self) -> Option<CaptureAction> {
        self.receiver.try_recv().ok()
    }

    pub fn registered_actions(&self) -> Vec<CaptureAction> {
        self.id_to_action.values().copied().collect()
    }
}

pub fn default_bindings() -> Vec<HotkeyBinding> {
    vec![
        HotkeyBinding {
            action: CaptureAction::FullScreen,
            modifiers: vec![],
            key: "PrintScreen".to_string(),
        },
        HotkeyBinding {
            action: CaptureAction::Region,
            modifiers: vec!["Control".to_string()],
            key: "PrintScreen".to_string(),
        },
        HotkeyBinding {
            action: CaptureAction::Window,
            modifiers: vec!["Alt".to_string()],
            key: "PrintScreen".to_string(),
        },
        HotkeyBinding {
            action: CaptureAction::ActiveMonitor,
            modifiers: vec!["Shift".to_string()],
            key: "PrintScreen".to_string(),
        },
        HotkeyBinding {
            action: CaptureAction::ScrollingCapture,
            modifiers: vec!["Control".to_string(), "Shift".to_string()],
            key: "PrintScreen".to_string(),
        },
    ]
}

fn parse_hotkey(binding: &HotkeyBinding) -> Result<HotKey> {
    let mut modifiers = Modifiers::empty();
    for m in &binding.modifiers {
        match m.to_lowercase().as_str() {
            "control" | "ctrl" => modifiers |= Modifiers::CONTROL,
            "alt" => modifiers |= Modifiers::ALT,
            "shift" => modifiers |= Modifiers::SHIFT,
            "super" | "win" | "meta" => modifiers |= Modifiers::SUPER,
            other => anyhow::bail!("Unknown modifier: {}", other),
        }
    }

    let code = match binding.key.to_lowercase().as_str() {
        "printscreen" | "prtsc" | "print" => Code::PrintScreen,
        "f1" => Code::F1,
        "f2" => Code::F2,
        "f3" => Code::F3,
        "f4" => Code::F4,
        "f5" => Code::F5,
        "f6" => Code::F6,
        "f7" => Code::F7,
        "f8" => Code::F8,
        "f9" => Code::F9,
        "f10" => Code::F10,
        "f11" => Code::F11,
        "f12" => Code::F12,
        other => anyhow::bail!("Unsupported key: {}", other),
    };

    Ok(HotKey::new(Some(modifiers), code))
}

fn format_binding(binding: &HotkeyBinding) -> String {
    let mut parts = binding.modifiers.clone();
    parts.push(binding.key.clone());
    parts.join("+")
}
