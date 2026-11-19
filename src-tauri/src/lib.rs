// Learn more about Tauri commands at https://tauri.app/develop/calling-rust/
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct GreetingResult {
    name: String,
    character_count: usize,
}

#[tauri::command]
fn greet(name: &str) -> Result<GreetingResult, String> {
    let name = name.trim();
    if name == "error" {
        return Err("name_is_error".to_owned());
    }

    let name = name.to_owned();
    let character_count = name.chars().count();

    Ok(GreetingResult {
        name,
        character_count,
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![greet])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::greet;

    #[test]
    fn greet_trims_name_and_counts_unicode_characters() {
        let result = greet("  あい  ").expect("valid names should be greeted");

        assert_eq!(result.name, "あい");
        assert_eq!(result.character_count, 2);
    }

    #[test]
    fn greet_returns_an_error_for_the_reserved_error_name() {
        assert!(matches!(
            greet(" error "),
            Err(error) if error == "name_is_error"
        ));
    }
}
