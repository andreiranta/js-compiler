use std::fs;

use cli::Cli;
use compiler;

fn main() {
    let cli = Cli::new();
    let params = cli.run();

    let source_code = fs::read_to_string(&params.input).unwrap();
    let ast = parser::parse(source_code.as_str());
    compiler::compile_to_binary(
        &ast,
        &params.output,
        params.obj,
        params.debug_memory,
    );
}
