
#[derive(Debug)]
pub enum Stmt {
    Expr(Expr),
    Let { name: String, value: Expr },
}

#[derive(Debug, Clone, Copy)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Debug)]
pub enum Expr {
    Int(i32),
    Str(String),
    Ident(String),
    Assign {
        name: String,
        value: Box<Expr>,
    },
    ConsoleLog(Box<Expr>),
    Binary {
        left: Box<Expr>,
        op: BinOp,
        right: Box<Expr>,
    }
}