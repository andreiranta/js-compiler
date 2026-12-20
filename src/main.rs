use std::fs;
use std::io;
use std::path::PathBuf;

use clap::{CommandFactory, Parser, ValueHint};
use clap_complete::{generate, Shell};

mod ast;
mod analysis;
mod codegen;
mod parser;

#[derive(Parser)]
#[command(name = "rust-ts-compiler", version, about = "")]
struct Cli {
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

fn main() {
    let cli = Cli::parse();

    if let Some(shell) = cli.completions {
        let mut cmd = Cli::command();
        let name = cmd.get_name().to_string();
        generate(shell, &mut cmd, name, &mut io::stdout());
        return;
    }

    let input = cli.input.expect("required unless --completions is set");
    let output = cli.output.expect("required unless --completions is set");

    let debug_memory = cli.debug_memory;
    let source_code = fs::read_to_string(&input.display().to_string()).unwrap();

    let ast = parser::parse(source_code.as_str());
    codegen::compile_to_binary(&ast, &output.display().to_string(), cli.obj, debug_memory);
}