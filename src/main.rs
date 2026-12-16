use std::fs;
mod ast;
mod codegen;
mod parser;

fn main() {
    let source_code = fs::read_to_string("./test/fun-stuff/fibo.ts").unwrap();

    let ast = parser::parse(source_code.as_str());
    codegen::compile_to_binary(&ast, "app");
}