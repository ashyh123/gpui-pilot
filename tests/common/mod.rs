use gpui_pilot::protocol::Operation;
use serde_json::Value;

pub fn validate_ui_operation(params: &Value) -> Result<Operation, String> {
    let mut stripped = params.clone();
    if let Some(map) = stripped.as_object_mut() {
        map.remove("window");
        map.remove("guard");
    }
    serde_json::from_value::<Operation>(stripped).map_err(|e| e.to_string())
}
