
#[derive(Debug)]
pub enum Stmt {
    Expr(Expr),
}

#[derive(Debug)]
pub enum Expr {
    Str(String),
    ConsoleLog(Box<Expr>),
}