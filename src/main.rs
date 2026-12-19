use std::env;
use std::fs;
mod ast;
mod analysis;
mod codegen;
mod parser;

fn main() {
    let path = env::args().nth(1).expect("Please provide a path to the source code file.");
    let source_code = fs::read_to_string(&path).unwrap();

    let ast = parser::parse(source_code.as_str());
    codegen::compile_to_binary(&ast, "app");
}