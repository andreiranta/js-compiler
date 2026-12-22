use std::io;
use std::path::PathBuf;
use std::process;

use clap::{CommandFactory, Parser, ValueHint};
use clap_complete::{generate, Shell};

pub struct CliParams {
    pub input: String,
    pub output: String,
    pub obj: bool,
    pub debug_memory: bool,
}

#[derive(Parser)]
#[command(name = "rust-ts-compiler", version, about = "")]
pub struct Cli {
    #[arg(long)]
    /// Debug memory during execution of the binary
    debug_memory: bool,

    /// Input file path
    #[arg(
        short = 'i',
        long = "in",
        value_hint = ValueHint::FilePath,
        required_unless_present = "completions"
    )]
    input: Option<PathBuf>,

    /// Output file path
    #[arg(
        short = 'o',
        long = "out",
        value_hint = ValueHint::FilePath,
        required_unless_present = "completions"
    )]
    output: Option<PathBuf>,

    /// Keep obj file after linking
    #[arg(long)]
    obj: bool,

    /// Generate shell completion script and exit
    #[arg(long, value_enum)]
    completions: Option<Shell>,
}

impl Cli {
    pub fn new() -> Self {
        Self::parse()
    }

    pub fn run(self) -> CliParams {
        if let Some(shell) = self.completions {
            let mut cmd = Self::command();
            let name = cmd.get_name().to_string();
            generate(shell, &mut cmd, name, &mut io::stdout());
            process::exit(0);
        }

        CliParams {
            input: self.input.expect("required unless --completions is set").display().to_string(),
            output: self.output.expect("required unless --completions is set").display().to_string(),
            obj: self.obj,
            debug_memory: self.debug_memory,
        }
    }
}
