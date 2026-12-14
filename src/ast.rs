
#[derive(Debug)]
pub enum Stmt {
    Expr(Expr),
    Let { name: String, value: Expr },
}

#[derive(Debug)]
pub enum Expr {
    Int(i32),
    Str(String),
    Ident(String),
    ConsoleLog(Box<Expr>),
}