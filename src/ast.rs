
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BindingId(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ArraySiteId(pub usize);

#[derive(Debug)]
pub enum Stmt {
    Expr(Expr),
    Let { id: BindingId, name: String, value: Expr },
    Block(Vec<Stmt>),
    If {
        cond: Expr,
        then_branch: Box<Stmt>,
        else_branch: Option<Box<Stmt>>,
    },
    While {
        cond: Expr,
        body: Box<Stmt>,
    },
    For {
        init: Option<Box<Stmt>>,
        cond: Option<Expr>,
        update: Option<Expr>,
        body: Box<Stmt>,
    },
    Break,
    Continue,
    FnDecl {
        name: String,
        params: Vec<Param>,
        body: Vec<Stmt>,
    },
    Return(Option<Expr>),
}

#[derive(Debug, Clone, Copy)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne
}

#[derive(Debug, Clone, Copy)]
pub enum LogicalOp {
    And,
    Or,
}

#[derive(Debug, Clone, Copy)]
pub enum UpdateOp {
    Inc,
    Dec,
}

#[derive(Debug)]
pub enum Expr {
    Int(i32),
    Float(f64),
    Bool(bool),
    Str(String),
    Ident(String),
    Not(Box<Expr>),
    Assign {
        name: String,
        value: Box<Expr>,
    },
    Logical {
        left: Box<Expr>,
        op: LogicalOp,
        right: Box<Expr>,
    },
    Update {
        name: String,
        op: UpdateOp,
        prefix: bool,
    },
    // TEMPORARY: Remove once `console` is a read-only builtin object and `console.log`
    // parses as a regular member call backed by a builtin function implementation.
    ConsoleLog(Vec<Expr>),
    Binary {
        left: Box<Expr>,
        op: BinOp,
        right: Box<Expr>,
    },
    Call {
        name: String,
        args: Vec<Expr>,
    },
    ArrayLit {
        site: ArraySiteId,
        elements: Vec<Expr>,
    },
    NewArray {
        site: ArraySiteId,
        length: Box<Expr>,
    },
    Index {
        object: Box<Expr>,
        index: Box<Expr>,
    },
    IndexAssign {
        object: Box<Expr>,
        index: Box<Expr>,
        value: Box<Expr>,
    },
    // TEMPORARY: Direct member/method nodes until objects and read-only
    // builtin descriptors (e.g., `Array`, `console`, `globalThis`) land.
    Member {
        object: Box<Expr>,
        prop: String,
    },
    MethodCall {
        object: Box<Expr>,
        method: String,
        args: Vec<Expr>,
    },
}

#[derive(Debug)]
pub struct Param {
    pub id: BindingId,
    pub name: String,
}