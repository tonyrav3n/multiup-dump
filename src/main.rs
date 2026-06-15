mod privatebin;

use regex::Regex;
use std::fs;
use std::io::{stdout, Write};
use std::path::PathBuf;
use std::process::{self, Command};
use crossterm::{
    cursor,
    event::{self, Event, KeyCode},
    execute, queue,
    style::{Color, Print, ResetColor, SetForegroundColor},
    terminal::{self, disable_raw_mode, enable_raw_mode},
};

const GREEN: &str = "\x1b[32m";
const RED: &str = "\x1b[31m";
const CYAN: &str = "\x1b[36m";
const RESET: &str = "\x1b[0m";

fn usage(prog: &str) {
    eprintln!("Usage:  {} <paste-url> [OPTIONS]", prog);
    eprintln!();
    eprintln!("  <paste-url>         PrivateBin URL — MUST be in double-quotes");
    eprintln!("  --password P        Paste password, if the paste is password-protected.");
    eprintln!("  --output FILE       Output file path (overrides the auto-generated name).");
    eprintln!("  --stdout            Print links to terminal instead of saving to a file.");
    eprintln!();
}

fn interactive_select(prompt_msg: &str, items: &[String]) -> std::io::Result<Option<Vec<String>>> {
    let mut selected = vec![true; items.len()];
    let mut cursor_pos = 0;
    let mut stdout = stdout();

    enable_raw_mode()?;
    execute!(stdout, cursor::Hide)?;

    let mut window_start = 0;

    loop {
        let (cols, rows) = terminal::size().unwrap_or((80, 24));
        // Leave room for 1 line of prompt, 2 lines of instructions/empty, so -4
        let window_size = (rows as usize).saturating_sub(4).max(5);

        if cursor_pos < window_start {
            window_start = cursor_pos;
        } else if cursor_pos >= window_start + window_size {
            window_start = cursor_pos - window_size + 1;
        }

        queue!(stdout, terminal::Clear(terminal::ClearType::FromCursorDown))?;
        queue!(stdout, Print(format!("{}\r\n", prompt_msg)))?;
        
        let end = (window_start + window_size).min(items.len());
        for i in window_start..end {
            let item = &items[i];
            let is_hovered = i == cursor_pos;
            let is_selected = selected[i];

            let prefix = if is_hovered { "> " } else { "  " };
            let checkbox = if is_selected { "[x]" } else { "[ ]" };
            
            if is_hovered {
                queue!(stdout, SetForegroundColor(Color::Cyan))?;
            } else if is_selected {
                queue!(stdout, SetForegroundColor(Color::Green))?;
            }

            // Truncate item if it's too long for terminal width
            let mut display_item = item.clone();
            let max_len = (cols as usize).saturating_sub(10);
            if display_item.len() > max_len && max_len > 3 {
                display_item.truncate(max_len - 3);
                display_item.push_str("...");
            }

            queue!(stdout, Print(format!("{}{} {}\r\n", prefix, checkbox, display_item)))?;
            queue!(stdout, ResetColor)?;
        }
        
        queue!(stdout, Print("\r\n(↑/↓: Move, Space: Toggle, 'a': All, 'i': Invert, Enter: Confirm, Esc: Cancel)\r\n"))?;
        stdout.flush()?;

        if let Event::Key(key) = event::read()? {
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => { if cursor_pos > 0 { cursor_pos -= 1; } }
                KeyCode::Down | KeyCode::Char('j') => { if cursor_pos < items.len() - 1 { cursor_pos += 1; } }
                KeyCode::PageUp => { cursor_pos = cursor_pos.saturating_sub(window_size); }
                KeyCode::PageDown => { cursor_pos = (cursor_pos + window_size).min(items.len() - 1); }
                KeyCode::Char(' ') => { selected[cursor_pos] = !selected[cursor_pos]; }
                KeyCode::Char('a') => {
                    let all_selected = selected.iter().all(|&x| x);
                    for s in &mut selected { *s = !all_selected; }
                }
                KeyCode::Char('i') => { for s in &mut selected { *s = !*s; } }
                KeyCode::Enter => { break; }
                KeyCode::Esc | KeyCode::Char('q') => {
                    execute!(stdout, terminal::Clear(terminal::ClearType::FromCursorDown))?;
                    execute!(stdout, cursor::Show)?;
                    disable_raw_mode()?;
                    return Ok(None);
                }
                _ => {}
            }
        }

        let printed_lines = (end - window_start) + 3;
        execute!(stdout, cursor::MoveUp(printed_lines as u16))?;
    }

    execute!(stdout, terminal::Clear(terminal::ClearType::FromCursorDown))?;
    execute!(stdout, cursor::Show)?;
    disable_raw_mode()?;

    let result = items.iter().enumerate()
        .filter(|(i, _)| selected[*i])
        .map(|(_, item)| item.clone())
        .collect();
        
    Ok(Some(result))
}

fn extract_game_name(links: &[String], paste_text: &str) -> String {
    // Try to parse from MultiUp URL directly
    for link in links {
        if let Some(last_slash) = link.rfind('/') {
            let filename = &link[last_slash + 1..];
            if filename.len() > 5 {
                let mut clean_name = filename.split("_--_").next().unwrap_or(filename);
                clean_name = clean_name.split("_CRACKED").next().unwrap_or(clean_name);
                clean_name = clean_name.split(".part").next().unwrap_or(clean_name);
                let clean_name = clean_name.trim_matches('_');
                if !clean_name.is_empty() {
                    return clean_name.to_string();
                }
            }
        }
    }
    
    // Fallback to paste text
    for line in paste_text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("http") { continue; }
        let sanitized: String = line.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' }).collect();
        let sanitized = sanitized.trim_matches('_').to_string();
        if sanitized.len() >= 2 { return sanitized; }
    }
    "download".to_string()
}

fn build_output_path(game_name: &str) -> PathBuf {
    let filename = format!("{}_multiup_links.txt", game_name);
    match dirs::document_dir() {
        Some(dir) => {
            if let Err(e) = fs::create_dir_all(&dir) {
                eprintln!("WARN: could not create Documents dir: {} -- saving here instead.", e);
                return PathBuf::from(filename);
            }
            dir.join(filename)
        }
        None => PathBuf::from(filename),
    }
}

#[tokio::main]
async fn main() {
    let raw_args: Vec<String> = std::env::args().collect();
    let prog = raw_args.first().map(String::as_str).unwrap_or("multiup-dump");

    let mut url: Option<String> = None;
    let mut password: Option<String> = None;
    let mut output_override: Option<PathBuf> = None;
    let mut use_stdout = false;

    let mut i = 1usize;
    while i < raw_args.len() {
        match raw_args[i].as_str() {
            "--password" | "-p" => {
                i += 1;
                password = raw_args.get(i).cloned();
            }
            "--output" | "-o" => {
                i += 1;
                output_override = raw_args.get(i).map(PathBuf::from);
            }
            "--stdout" => {
                use_stdout = true;
            }
            "--dump-raw" => {
                std::env::set_var("DUMP_RAW", "1");
            }
            "--help" | "-h" => {
                usage(prog);
                process::exit(0);
            }
            arg if !arg.starts_with('-') => {
                url = Some(arg.to_string());
            }
            _ => {}
        }
        i += 1;
    }

    let url = match url {
        Some(u) => u.replace(|c: char| c.is_whitespace(), ""),
        None => { usage(prog); process::exit(1); }
    };

    println!("{}Decrypting paste...{}", CYAN, RESET);
    let paste_text = match privatebin::fetch_and_decrypt(&url, password.as_deref()).await {
        Ok(text) => text,
        Err(e) => {
            eprintln!("{}Error: {:#}{}", RED, e, RESET);
            process::exit(1);
        }
    };

    if std::env::var("DUMP_RAW").is_ok() {
        println!("{}", paste_text);
        return;
    }

    let mu_re = Regex::new(r#"https?://(?:www\.)?multiup\.(?:org|io|eu)/(?:download|en/download|fr/download)/[a-fA-F0-9]+/[^\s"'<>\r\n)}\]]+"#).unwrap();
    let mut mu_links: Vec<String> = mu_re.find_iter(&paste_text)
        .map(|m| m.as_str().trim_end_matches(|c: char| c == '.' || c == ',' || c == ';' || c == ')' || c == ']').to_string())
        .collect();

    // Remove duplicates
    let mut seen = std::collections::HashSet::new();
    mu_links.retain(|link| seen.insert(link.clone()));
    
    // Sort strictly by the filename at the end of the URL, ignoring the random hash
    mu_links.sort_by_key(|link| link.rsplit('/').next().unwrap_or(link).to_lowercase());

    if mu_links.is_empty() {
        eprintln!("{}No MultiUp links found in the paste.{}", RED, RESET);
        process::exit(1);
    }

    let game_name = extract_game_name(&mu_links, &paste_text);
    
    let selected_links = match interactive_select("Select the links you want to export:", &mu_links) {
        Ok(Some(links)) => links,
        Ok(None) | Err(_) => {
            eprintln!("{}Selection cancelled. Exiting.{}", RED, RESET);
            process::exit(1);
        }
    };

    if selected_links.is_empty() {
        println!("{}No links selected. Exiting.{}", CYAN, RESET);
        return;
    }

    let all_links = selected_links.join("\n");
    let mut copied = false;
    // 1. Try cross-platform native clipboard (Windows, Mac, Linux Desktop)
    #[cfg(not(target_os = "android"))]
    {
        if let Ok(mut clipboard) = arboard::Clipboard::new() {
            if clipboard.set_text(all_links.clone()).is_ok() {
                copied = true;
            }
        }
    }
    
    // 2. Fallback to Termux API for Android (or if arboard failed)
    if !copied {
        if Command::new("termux-clipboard-set").arg(&all_links).output().is_ok() {
            copied = true;
        }
    }

    if use_stdout {
        println!("{}", all_links);
        return;
    }

    let output_path = output_override.unwrap_or_else(|| build_output_path(&game_name));
    println!("{}Found {} MultiUp links for '{}', exporting {}{}", CYAN, mu_links.len(), game_name, selected_links.len(), RESET);

    match fs::write(&output_path, &all_links) {
        Ok(()) => {
            println!("\n{}✓ Done! Extracted {} links -> {}{}", GREEN, selected_links.len(), output_path.display(), RESET);
            if copied {
                println!("{}✓ Links also copied to clipboard!{}", GREEN, RESET);
            }
        }
        Err(e) => {
            eprintln!("{}Failed to write '{}': {} — printing to stdout instead.{}", RED, output_path.display(), e, RESET);
            for link in &selected_links {
                println!("{}", link);
            }
        }
    }
}
