use clap::Parser as _;

use treater::app::App;
use treater::cli::Cli;
use treater::event::{AppEvent, EventLoop};
use treater::source;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();

    let (source_tx, source_rx) = tokio::sync::mpsc::channel(1000);
    let mut app = App::new();

    // Spawn file/directory sources for CLI args
    for path in &cli.paths {
        if path.is_dir() {
            app.open_dir_files(path, source_tx.clone());
        } else {
            let label = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.display().to_string());
            let source_id = source::file::spawn_file_source(path.clone(), source_tx.clone());
            app.add_source_tab(label, source_id);
        }
    }

    // If stdin is piped (not a TTY), spawn a stdin source
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        let source_id = source::stdin::spawn_stdin_source(source_tx.clone());
        app.add_source_tab("stdin".to_string(), source_id);
    }

    // If no sources were added and stdin isn't piped, open the file browser
    if app.tabs.is_empty() {
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("/"));
        app.input_mode = treater::state::input::InputMode::FileBrowser(
            treater::source::browser::FileBrowserState::new(cwd),
        );
    }

    // Store a sender clone so the file browser can spawn new sources
    app.source_tx = Some(source_tx.clone());

    // Drop the sender so the channel closes once all source tasks finish
    drop(source_tx);

    // Install a panic hook that restores the terminal before printing the panic
    let original_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_info| {
        ratatui::restore();
        original_hook(panic_info);
    }));

    let mut terminal = ratatui::init();
    let mut event_loop = EventLoop::new(source_rx);

    loop {
        terminal.draw(|frame| app.view(frame))?;

        match event_loop.next().await {
            AppEvent::Terminal(evt) => {
                app.handle_event(evt);
            }
            AppEvent::Source(evt) => {
                app.handle_source_event(evt);
            }
            AppEvent::Tick => {
                if let Some(tab) = app.active_content_tab_mut() {
                    if tab.view.tail_mode {
                        let len = tab.filtered_ids.len();
                        if len > 0 {
                            tab.view.selected = len - 1;
                        }
                    }
                    let h = terminal.size()?.height.saturating_sub(3) as usize;
                    tab.view.clamp_scroll(h);
                }
            }
        }

        if app.should_quit {
            break;
        }
    }

    ratatui::restore();
    Ok(())
}
