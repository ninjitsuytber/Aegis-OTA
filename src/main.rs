use slint::{ComponentHandle, SharedString, ModelRc, VecModel, Model};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use tokio::runtime::Runtime;
use sysinfo::{System, Disks, Networks, Components};
use serde_json::json;

slint::include_modules!();

#[derive(Clone)]
struct AppSettings {
    provider: String,
    api_model: String,
    gemini_api_key: String,
    openai_api_key: String,
    anthropic_api_key: String,
    mcp_command: String,
}

use syntect::parsing::SyntaxSet;
use syntect::highlighting::{ThemeSet, Style};
use syntect::easy::HighlightLines;
use syntect::util::LinesWithEndings;
use slint::Color;
use std::sync::OnceLock;

static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();
static THEME_SET: OnceLock<ThemeSet> = OnceLock::new();
static HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

fn get_client() -> reqwest::Client {
    HTTP_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent("AegisOTA/0.1")
            .timeout(std::time::Duration::from_secs(30))
            .pool_idle_timeout(std::time::Duration::from_secs(90))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    }).clone()
}

fn highlight_code(code: &str, ext: &str) -> ModelRc<ModelRc<HighlightToken>> {
    let ps = SYNTAX_SET.get_or_init(|| SyntaxSet::load_defaults_newlines());
    let ts = THEME_SET.get_or_init(|| ThemeSet::load_defaults());
    
    let syntax = ps.find_syntax_by_extension(ext).unwrap_or_else(|| ps.find_syntax_plain_text());
    let mut h = HighlightLines::new(syntax, &ts.themes["base16-ocean.dark"]);
    
    let mut lines_model: Vec<ModelRc<HighlightToken>> = Vec::new();
    
    for line in LinesWithEndings::from(code) {
        let ranges: Vec<(Style, &str)> = h.highlight_line(line, &ps).unwrap();
        let mut tokens_model: Vec<HighlightToken> = Vec::new();
        
        for &(style, text) in ranges.iter() {
            let r = style.foreground.r;
            let g = style.foreground.g;
            let b = style.foreground.b;
            tokens_model.push(HighlightToken {
                text: text.into(),
                color: Color::from_rgb_u8(r, g, b),
            });
        }
        lines_model.push(ModelRc::from(Rc::new(VecModel::from(tokens_model))));
    }
    
    ModelRc::from(Rc::new(VecModel::from(lines_model)))
}

fn score_model(name: &str) -> i32 {
    let mut score = 0;
    let name_lower = name.to_lowercase();
    
    
    if name_lower.contains("2.5") || name_lower.contains("4.5") || name_lower.contains("3.7") { score += 5000; }
    else if name_lower.contains("2.0") || name_lower.contains("o3") || name_lower.contains("3.5") { score += 4000; }
    else if name_lower.contains("1.5") || name_lower.contains("o1") || name_lower.contains("4o") { score += 3000; }
    else if name_lower.contains("4") || name_lower.contains("opus") { score += 2000; }
    else if name_lower.contains("3") { score += 1000; }
    
    
    if name_lower.contains("pro") || name_lower.contains("opus") { score += 500; }
    else if name_lower.contains("sonnet") { score += 400; }
    else if name_lower.contains("flash") || name_lower.contains("haiku") || name_lower.contains("mini") { score += 100; }
    else if name_lower.contains("lite") { score += 50; }
    
    
    if name_lower.contains("exp") || name_lower.contains("preview") || name_lower.contains("latest") {
        score -= 50;
    }
    
    score
}

async fn fetch_models(provider: String, api_key: String) -> Vec<SharedString> {
    let client = get_client();
    match provider.as_str() {
        "Google Gemini" => {
            if api_key.is_empty() {
                return vec![];
            }
            let url = format!("https://generativelanguage.googleapis.com/v1beta/models?key={}", api_key);
            match client.get(&url).send().await {
                Ok(resp) => {
                    if let Ok(json) = resp.json::<serde_json::Value>().await {
                        if let Some(models) = json["models"].as_array() {
                            let mut results: Vec<SharedString> = Vec::new();
                            for m in models {
                                if let Some(name) = m["name"].as_str() {
                                    if m["supportedGenerationMethods"].as_array().map_or(false, |methods| methods.iter().any(|m| m.as_str() == Some("generateContent"))) {
                                        results.push(name.replace("models/", "").into());
                                    }
                                }
                            }
                            if !results.is_empty() {
                                results.sort_by(|a, b| score_model(b.as_str()).cmp(&score_model(a.as_str())).then_with(|| b.as_str().cmp(a.as_str())));
                                return results;
                            }
                        }
                    }
                    vec![]
                }
                Err(_) => vec![]
            }
        },
        "OpenAI" => {
            if api_key.is_empty() {
                return vec![];
            }
            let url = "https://api.openai.com/v1/models";
            match client.get(url).bearer_auth(api_key).send().await {
                Ok(resp) => {
                    if let Ok(json) = resp.json::<serde_json::Value>().await {
                        if let Some(data) = json["data"].as_array() {
                            let mut results: Vec<SharedString> = data.iter()
                                .filter_map(|m| m["id"].as_str())
                                .filter(|id| id.contains("gpt") || id.contains("o1") || id.contains("o3"))
                                .map(|id| id.into())
                                .collect();
                            if !results.is_empty() {
                                results.sort_by(|a, b| score_model(b.as_str()).cmp(&score_model(a.as_str())).then_with(|| b.as_str().cmp(a.as_str())));
                                return results;
                            }
                        }
                    }
                    vec![]
                }
                Err(_) => vec![]
            }
        },
        "Anthropic" => {
            if api_key.is_empty() {
                return vec![];
            }
            let url = "https://api.anthropic.com/v1/models";
            match client.get(url).header("x-api-key", api_key).header("anthropic-version", "2023-06-01").send().await {
                Ok(resp) => {
                    if let Ok(json) = resp.json::<serde_json::Value>().await {
                        if let Some(data) = json["data"].as_array() {
                            let mut results: Vec<SharedString> = data.iter()
                                .filter_map(|m| m["id"].as_str())
                                .filter(|id| id.contains("claude"))
                                .map(|id| id.into())
                                .collect();
                            if !results.is_empty() {
                                results.sort_by(|a, b| score_model(b.as_str()).cmp(&score_model(a.as_str())).then_with(|| b.as_str().cmp(a.as_str())));
                                return results;
                            }
                        }
                    }
                    vec![]
                }
                Err(_) => vec![]
            }
        },
        "Ollama (Local)" => {
            let url = "http://127.0.0.1:11434/api/tags";
            match client.get(url).send().await {
                Ok(resp) => {
                    if let Ok(json) = resp.json::<serde_json::Value>().await {
                        if let Some(models) = json["models"].as_array() {
                            let mut results: Vec<SharedString> = models.iter()
                                .filter_map(|m| m["name"].as_str())
                                .map(|n| n.into())
                                .collect();
                            if !results.is_empty() {
                                results.sort_by(|a, b| score_model(b.as_str()).cmp(&score_model(a.as_str())).then_with(|| b.as_str().cmp(a.as_str())));
                                return results;
                            }
                        }
                    }
                    vec![]
                }
                Err(_) => vec![]
            }
        },
        _ => vec![]
    }
}

async fn verify_api(provider: String, model: String, api_key: String) -> String {
    let api_key = api_key.trim();
    if api_key.is_empty() && provider != "Ollama (Local)" {
        return "Error: API Key missing".to_string();
    }
    
    let client = get_client();
    match provider.as_str() {
        "Google Gemini" => {
            let model_id = if model.is_empty() { "gemini-2.0-pro-exp-02-05" } else { &model };
            let url = format!("https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}", model_id, api_key);
            let body = json!({
                "contents": [{ "parts": [{ "text": "Hello" }] }]
            });
            match client.post(&url).json(&body).send().await {
                Ok(resp) => if resp.status().is_success() { "Verification Successful!".to_string() } else { format!("Failed: HTTP {}", resp.status()) },
                Err(_) => "Network Error".to_string()
            }
        },
        "OpenAI" => {
            let model_id = if model.is_empty() { "gpt-4o" } else { &model };
            let url = "https://api.openai.com/v1/chat/completions";
            let body = json!({
                "model": model_id,
                "messages": [{"role": "user", "content": "Hello"}]
            });
            match client.post(url).bearer_auth(api_key).json(&body).send().await {
                Ok(resp) => if resp.status().is_success() { "Verification Successful!".to_string() } else { format!("Failed: HTTP {}", resp.status()) },
                Err(_) => "Network Error".to_string()
            }
        },
        "Anthropic" => {
            let model_id = if model.is_empty() { "claude-3-5-sonnet-20240620" } else { &model };
            let url = "https://api.anthropic.com/v1/messages";
            let body = json!({
                "model": model_id,
                "max_tokens": 10,
                "messages": [{"role": "user", "content": "Hello"}]
            });
            match client.post(url).header("x-api-key", api_key).header("anthropic-version", "2023-06-01").json(&body).send().await {
                Ok(resp) => if resp.status().is_success() { "Verification Successful!".to_string() } else { format!("Failed: HTTP {}", resp.status()) },
                Err(_) => "Network Error".to_string()
            }
        },
        "Ollama (Local)" => {
            let url = "http://127.0.0.1:11434/api/tags";
            match client.get(url).send().await {
                Ok(resp) => if resp.status().is_success() { "Verification Successful!".to_string() } else { format!("Failed: HTTP {}", resp.status()) },
                Err(_) => "Local Server Unreachable".to_string()
            }
        },
        _ => "Unknown Provider".to_string()
    }
}

async fn process_llm_request(settings: AppSettings, prompt: String) -> String {
    let api_key_raw = match settings.provider.as_str() {
        "Google Gemini" => settings.gemini_api_key.clone(),
        "OpenAI" => settings.openai_api_key.clone(),
        "Anthropic" => settings.anthropic_api_key.clone(),
        _ => "".to_string(),
    };
    let api_key = api_key_raw.trim();

    if api_key.is_empty() && settings.provider != "Ollama (Local)" {
        return "Error: API Key is required for cloud providers. Please configure it in Settings.".to_string();
    }

    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).build().unwrap_or_else(|_| reqwest::Client::new());
    
    let mcp_status = if !settings.mcp_command.is_empty() {
        format!("\n[MCP] Tools available from: {}", settings.mcp_command)
    } else {
        "".to_string()
    };

    match settings.provider.as_str() {
        "Google Gemini" => {
            let model_id = if settings.api_model.is_empty() { "gemini-2.0-pro-exp-02-05" } else { &settings.api_model };
            let url = format!("https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}", model_id, api_key);
            let body = json!({
                "contents": [{ "parts": [{ "text": prompt }] }]
            });
            match client.post(&url).json(&body).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    let text_resp = resp.text().await.unwrap_or_default();
                    if status.is_success() {
                        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text_resp) {
                            if let Some(text) = json["candidates"][0]["content"]["parts"][0]["text"].as_str() {
                                return format!("Gemini:\n{}{}", text.trim(), mcp_status);
                            }
                        }
                    }
                    format!("Gemini API Error ({}):\n{}", status, text_resp)
                }
                Err(e) => format!("Network Error: {}", e),
            }
        },
        "OpenAI" => {
            let model_id = if settings.api_model.is_empty() { "gpt-4o" } else { &settings.api_model };
            let url = "https://api.openai.com/v1/chat/completions";
            let body = json!({
                "model": model_id,
                "messages": [{"role": "user", "content": prompt}]
            });
            match client.post(url).bearer_auth(api_key).json(&body).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    let text_resp = resp.text().await.unwrap_or_default();
                    if status.is_success() {
                        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text_resp) {
                            if let Some(text) = json["choices"][0]["message"]["content"].as_str() {
                                return format!("OpenAI:\n{}{}", text.trim(), mcp_status);
                            }
                        }
                    }
                    format!("OpenAI API Error ({}):\n{}", status, text_resp)
                }
                Err(e) => format!("Network Error: {}", e),
            }
        },
        "Anthropic" => {
            let model_id = if settings.api_model.is_empty() { "claude-3-5-sonnet-20240620" } else { &settings.api_model };
            let url = "https://api.anthropic.com/v1/messages";
            let body = json!({
                "model": model_id,
                "max_tokens": 1024,
                "messages": [{"role": "user", "content": prompt}]
            });
            match client.post(url)
                .header("x-api-key", api_key)
                .header("anthropic-version", "2023-06-01")
                .json(&body).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    let text_resp = resp.text().await.unwrap_or_default();
                    if status.is_success() {
                        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text_resp) {
                            if let Some(text) = json["content"][0]["text"].as_str() {
                                return format!("Anthropic:\n{}{}", text.trim(), mcp_status);
                            }
                        }
                    }
                    format!("Anthropic API Error ({}):\n{}", status, text_resp)
                }
                Err(e) => format!("Network Error: {}", e),
            }
        },
        "Ollama (Local)" => {
            let model_id = if settings.api_model.is_empty() { "llama3" } else { &settings.api_model };
            let url = "http://127.0.0.1:11434/api/generate";
            let body = json!({
                "model": model_id,
                "prompt": prompt,
                "stream": false
            });
            match client.post(url).json(&body).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    let text_resp = resp.text().await.unwrap_or_default();
                    if status.is_success() {
                        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text_resp) {
                            if let Some(text) = json["response"].as_str() {
                                return format!("Ollama:\n{}{}", text.trim(), mcp_status);
                            }
                        }
                    }
                    format!("Ollama API Error ({}):\n{}", status, text_resp)
                }
                Err(e) => format!("Network Error: {}", e),
            }
        },
        _ => "Error: Unknown provider selected.".to_string(),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let rt = Runtime::new()?;
    let main_window = MainWindow::new()?;

    let app_settings = Arc::new(Mutex::new(AppSettings {
        provider: "Google Gemini".to_string(),
        api_model: "Gemini 2.0 Pro".to_string(),
        gemini_api_key: "".to_string(),
        openai_api_key: "".to_string(),
        anthropic_api_key: "".to_string(),
        mcp_command: "".to_string(),
    }));

    main_window.on_open_url(move |provider| {
        let url = match provider.as_str() {
            "Google Gemini" => "https://aistudio.google.com/app/apikey",
            "OpenAI" => "https://platform.openai.com/api-keys",
            "Anthropic" => "https://console.anthropic.com/settings/keys",
            "Ollama (Local)" => "https://ollama.com",
            _ => "https://google.com",
        };
        let _ = std::process::Command::new("cmd").args(["/C", "start", url]).spawn();
    });
    
    let window_weak_verify = main_window.as_weak();
    let rt_handle_verify = rt.handle().clone();
    main_window.on_verify_api_key(move |provider, model, key| {
        if let Some(window) = window_weak_verify.upgrade() {
            window.set_verification_status("Verifying...".into());
            let weak_cb = window_weak_verify.clone();
            
            let p = provider.to_string();
            let m = model.to_string();
            let k = key.to_string();
            
            rt_handle_verify.spawn(async move {
                let result = verify_api(p, m, k).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak_cb.upgrade() {
                        w.set_verification_status(result.into());
                    }
                });
            });
        }
    });

    let window_weak_tier = main_window.as_weak();
    main_window.on_update_model_tier(move |tier| {
        if let Some(window) = window_weak_tier.upgrade() {
            let models: Vec<SharedString> = window.get_available_models().iter().collect();
            if models.is_empty() { return; }
            
            let selected = match tier.as_str() {
                "Strongest / Reasoning" => models.first().unwrap().clone(),
                "Fastest / Weakest" => models.last().unwrap().clone(),
                _ => models[models.len() / 2].clone(), 
            };
            window.set_api_model(selected);
        }
    });

    let window_weak_fetch = main_window.as_weak();
    let rt_handle_fetch = rt.handle().clone();
    main_window.on_fetch_models(move |provider, key| {
        if let Some(_window) = window_weak_fetch.upgrade() {
            let weak_cb = window_weak_fetch.clone();
            let p = provider.to_string();
            let k = key.to_string();
            
            rt_handle_fetch.spawn(async move {
                let results = fetch_models(p, k).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak_cb.upgrade() {
                        let new_model = Rc::new(VecModel::from(results.clone()));
                        w.set_available_models(ModelRc::from(new_model));
                        
                        let current_tier = w.get_api_model_tier().to_string();
                        if !results.is_empty() {
                            let selected = match current_tier.as_str() {
                                "Strongest / Reasoning" => results.first().unwrap().clone(),
                                "Fastest / Weakest" => results.last().unwrap().clone(),
                                _ => results[results.len() / 2].clone(), 
                            };
                            w.set_api_model(selected);
                        }
                    }
                });
            });
        }
    });

    
    let logs: Vec<SharedString> = vec![
        "Aegis OTA Initialized.".into(),
        "Listening for AI protocol configurations...".into(),
        "System Pulse: Active.".into(),
    ];
    let log_model = Rc::new(VecModel::from(logs));
    main_window.set_console_logs(ModelRc::from(log_model.clone()));
    
    
    let ai_logs: Vec<SharedString> = vec![];
    let ai_log_model = Rc::new(VecModel::from(ai_logs));
    main_window.set_ai_responses(ModelRc::from(ai_log_model.clone()));

    
    let mut sys = System::new_all();
    let disks = Disks::new_with_refreshed_list();
    let networks = Networks::new_with_refreshed_list();

    let mut devices_vec = Vec::new();
    
    
    for disk in disks.list() {
        let name = disk.name().to_str().unwrap_or("Unknown Disk").to_string();
        let mount = disk.mount_point().to_str().unwrap_or("Unknown").to_string();
        devices_vec.push(DeviceInfo {
            id: mount.clone().into(),
            name: name.into(),
            port: mount.into(),
            status: "Active".into(),
        });
    }

    
    for (name, data) in networks.iter() {
        let status = if data.mac_address().0.iter().all(|&b| b == 0) {
            "Warning"
        } else {
            "Active"
        };
        devices_vec.push(DeviceInfo {
            id: name.to_string().into(),
            name: name.to_string().into(),
            port: "Network".into(),
            status: status.into(),
        });
    }

    
    if let Ok(ports) = serialport::available_ports() {
        for port in ports {
            devices_vec.push(DeviceInfo {
                id: port.port_name.clone().into(),
                name: "Serial Device".into(),
                port: port.port_name.into(),
                status: "Active".into(),
            });
        }
    }

    let device_model = Rc::new(VecModel::from(devices_vec.clone()));
    main_window.set_devices(ModelRc::from(device_model.clone()));
    
    if let Some(first_dev) = devices_vec.first() {
        main_window.set_selected_device_id(first_dev.id.clone());
    }

    let main_window_weak_cmd = main_window.as_weak();
    let rt_handle = rt.handle().clone();
    let app_settings_cmd = app_settings.clone();
    
    main_window.on_command_entered(move |cmd| {
        let cmd_str = cmd.to_string();
        
        let settings_to_pass = if let Some(window) = main_window_weak_cmd.upgrade() {
            let mut current_ai: Vec<SharedString> = window.get_ai_responses().iter().collect();
            current_ai.push(format!("> User: {}", cmd_str).into());
            current_ai.push("Processing request...".into());
            window.set_ai_responses(ModelRc::from(Rc::new(VecModel::from(current_ai))));
            
            let mut settings = app_settings_cmd.lock().unwrap();
            settings.provider = window.get_api_provider().to_string();
            settings.api_model = window.get_api_model().to_string();
            settings.gemini_api_key = window.get_gemini_api_key().to_string();
            settings.openai_api_key = window.get_openai_api_key().to_string();
            settings.anthropic_api_key = window.get_anthropic_api_key().to_string();
            settings.mcp_command = window.get_mcp_command().to_string();
            settings.clone()
        } else {
            app_settings_cmd.lock().unwrap().clone()
        };
        
        let window_weak_async = main_window_weak_cmd.clone();
        
        rt_handle.spawn(async move {
            let response = process_llm_request(settings_to_pass, cmd_str).await;
            
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(window) = window_weak_async.upgrade() {
                    let mut current_ai: Vec<SharedString> = window.get_ai_responses().iter().collect();
                    
                    if current_ai.last().map_or(false, |s| s.as_str() == "Processing request...") {
                        current_ai.pop();
                    }
                    current_ai.push(response.into());
                    let new_ai_model = Rc::new(VecModel::from(current_ai));
                    window.set_ai_responses(ModelRc::from(new_ai_model));
                }
            });
        });
    });

    let main_window_weak_dev = main_window.as_weak();
    main_window.on_device_selected(move |id| {
        if let Some(window) = main_window_weak_dev.upgrade() {
            window.set_selected_device_id(id.clone());
            let mut current_logs: Vec<SharedString> = window.get_console_logs().iter().collect();
            current_logs.push(format!("Switched context to device: {}", id).into());
            let new_model = Rc::new(VecModel::from(current_logs));
            window.set_console_logs(ModelRc::from(new_model));
        }
    });

    let main_window_weak_edit = main_window.as_weak();
    main_window.on_source_code_edited(move |code| {
        if let Some(window) = main_window_weak_edit.upgrade() {
            let module = window.get_selected_module().to_string();
            let ext = std::path::Path::new(&module)
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("txt");
            let highlighted = highlight_code(&code, ext);
            window.set_highlighted_code(highlighted);
        }
    });

    
    let initial_code = main_window.get_source_code().to_string();
    let initial_highlight = highlight_code(&initial_code, "rs");
    main_window.set_highlighted_code(initial_highlight);

    let main_window_weak_set = main_window.as_weak();
    let app_settings_set = app_settings.clone();
    main_window.on_save_settings(move |provider, api_model, mcp_cmd, gemini_key, openai_key, anthropic_key| {
        if let Some(window) = main_window_weak_set.upgrade() {
            let mut settings = app_settings_set.lock().unwrap();
            settings.provider = provider.to_string();
            settings.api_model = api_model.to_string();
            settings.gemini_api_key = gemini_key.to_string();
            settings.openai_api_key = openai_key.to_string();
            settings.anthropic_api_key = anthropic_key.to_string();
            settings.mcp_command = mcp_cmd.to_string();
            
            let mut current_logs: Vec<SharedString> = window.get_console_logs().iter().collect();
            let key_to_show = match provider.as_str() {
                "Google Gemini" => &settings.gemini_api_key,
                "OpenAI" => &settings.openai_api_key,
                "Anthropic" => &settings.anthropic_api_key,
                _ => "",
            };
            let safe_key = if key_to_show.len() > 4 {
                format!("{}...", &key_to_show[..4])
            } else {
                "[EMPTY]".into()
            };
            current_logs.push(format!("Settings saved. Provider: {}, Model: {}, Key: {}, MCP: {}", provider, settings.api_model, safe_key, mcp_cmd).into());
            let new_model = Rc::new(VecModel::from(current_logs));
            window.set_console_logs(ModelRc::from(new_model));
        }
    });

    let window_weak_pulse = main_window.as_weak();
    rt.spawn(async move {
        let mut cpu_hist: Vec<f32> = vec![0.0; 40];
        let mut mem_hist: Vec<f32> = vec![0.0; 40];

        loop {
            sys.refresh_cpu_usage();
            sys.refresh_memory();
            
            let components = Components::new_with_refreshed_list();
            
            let mut max_temp = 0.0;
            for comp in components.iter() {
                let temp = comp.temperature().unwrap_or(0.0);
                if temp > max_temp {
                    max_temp = temp;
                }
            }
            
            let cpu_usage = sys.global_cpu_usage();
            let cpu_count = sys.cpus().len().max(1) as f32;
            let avg_cpu_usage = cpu_usage / cpu_count;
            let used_mb = sys.used_memory() / 1024 / 1024;
            let total_mb = sys.total_memory() / 1024 / 1024;
            let freq = sys.cpus().first().map(|c| c.frequency()).unwrap_or(0);
            
            let cpu_val = (avg_cpu_usage / 100.0) as f32;
            cpu_hist.remove(0);
            cpu_hist.push(cpu_val.clamp(0.0, 1.0));

            let mem_val = (used_mb as f32) / (total_mb as f32).max(1.0);
            mem_hist.remove(0);
            mem_hist.push(mem_val.clamp(0.0, 1.0));

            let cpu_usage_str: SharedString = format!("{:.1}%", avg_cpu_usage).into();
            let memory_usage_str: SharedString = format!("{} MB / {} MB", used_mb, total_mb).into();
            let temperature_str: SharedString = format!("{:.1} °C", max_temp).into();
            let frequency_str: SharedString = format!("{} MHz", freq).into();
            let cpu_hist_clone = cpu_hist.clone();
            let mem_hist_clone = mem_hist.clone();
            
            let weak = window_weak_pulse.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(window) = weak.upgrade() {
                    let pulse = SystemPulse {
                        cpu_usage: cpu_usage_str,
                        memory_usage: memory_usage_str,
                        temperature: temperature_str,
                        frequency: frequency_str,
                        cpu_history: ModelRc::from(Rc::new(VecModel::from(cpu_hist_clone))),
                        memory_history: ModelRc::from(Rc::new(VecModel::from(mem_hist_clone))),
                    };
                    window.set_system_pulse(pulse);
                }
            });
            
            tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
        }
    });

    
    main_window.invoke_fetch_models("Google Gemini".into(), "".into());

    main_window.run()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_api() {
        let client = get_client();
        let res = client.get("https://generativelanguage.googleapis.com").send().await;
        println!("Test verify HTTPS: {:?}", res);
    }
}
