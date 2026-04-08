use clap::Parser;

#[derive(Parser, Debug)]
#[command(name = "treater", about = "A joyful tracing log viewer")]
pub struct Cli {
    /// Files or directories to open
    pub paths: Vec<std::path::PathBuf>,
}
