//! Syntax tree. Expression ids are unique so types can be stored beside the tree.

#[derive(Clone, Copy, Debug)]
pub struct Span {
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Debug)]
pub struct Program {
    pub items: Vec<Item>,
}

#[derive(Clone, Debug)]
pub enum Item {
    Fn(FnItem),
    Struct(StructItem),
    Enum(EnumItem),
    Trait(TraitItem),
    Const(ConstItem),
    Impl(ImplItem),
    Extern(ExternItem),
    Mod(ModItem),
    Use(UseItem),
}

#[derive(Clone, Debug)]
pub struct ConstItem {
    pub is_pub: bool,
    pub name: String,
    pub ty: Option<Type>,
    pub expr: Expr,
    pub span: Span,
    pub name_span: Span,
}

#[derive(Clone, Debug)]
pub struct FnItem {
    pub is_pub: bool,
    pub test: bool,
    pub name: String,
    pub generics: Vec<String>,
    pub generic_bounds: Vec<(String, Vec<String>)>,
    pub params: Vec<Param>,
    pub ret: Option<Type>,
    pub body: Option<Block>,
    pub span: Span,
    pub name_span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    R,
    W,
    Own,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "r" => Some(Mode::R),
            "w" => Some(Mode::W),
            "own" => Some(Mode::Own),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub mode: Mode,
    pub ty: Option<Type>,
    pub default: Option<Expr>,
    pub is_self: bool,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Type {
    pub span: Span,
    pub kind: TypeKind,
}

#[derive(Clone, Debug)]
pub enum TypeKind {
    Path(Path, Vec<Type>),
    Bang(Box<Type>, Box<Type>),
    Union(Vec<Type>),
    Tuple(Vec<Type>),
    Array(Box<Type>, usize),
    Fn { params: Vec<Type>, ret: Box<Type> },
}

#[derive(Clone, Debug)]
pub struct Path {
    pub span: Span,
    pub segs: Vec<Seg>,
}

#[derive(Clone, Debug)]
pub struct Seg {
    pub name: String,
    pub tys: Vec<Type>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct StructItem {
    pub is_pub: bool,
    pub repr_c: bool,
    pub name: String,
    pub generics: Vec<String>,
    pub fields: Vec<Field>,
    pub span: Span,
    pub name_span: Span,
}

#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub ty: Type,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct EnumItem {
    pub is_pub: bool,
    pub name: String,
    pub generics: Vec<String>,
    pub variants: Vec<Variant>,
    pub span: Span,
    pub name_span: Span,
}

#[derive(Clone, Debug)]
pub struct Variant {
    pub name: String,
    pub fields: Vec<Type>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TraitItem {
    pub is_pub: bool,
    pub name: String,
    pub fns: Vec<FnItem>,
    pub span: Span,
    pub name_span: Span,
}

#[derive(Clone, Debug)]
pub struct ImplItem {
    pub trait_name: Option<String>,
    pub ty: Type,
    pub fns: Vec<FnItem>,
}

#[derive(Clone, Debug)]
pub struct ExternItem {
    pub abi: String,
    pub fns: Vec<FnItem>,
}

#[derive(Clone, Debug)]
pub struct ModItem {
    pub is_pub: bool,
    pub name: String,
    pub items: Option<Vec<Item>>,
    pub span: Span,
    pub name_span: Span,
    /// Module stem this body was loaded from. Empty when the body is inline.
    pub origin: String,
}

#[derive(Clone, Debug)]
pub struct UseItem {
    pub path: Path,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub stmts: Vec<Stmt>,
}

#[derive(Clone, Debug)]
pub struct Stmt {
    pub span: Span,
    pub kind: StmtKind,
}

#[derive(Clone, Debug)]
pub enum StmtKind {
    Let {
        mutable: bool,
        pat: Pat,
        mode: Option<Mode>,
        init: Expr,
    },
    Const {
        name: String,
        ty: Option<Type>,
        expr: Expr,
        name_span: Span,
    },
    Defer(Expr),
    Return(Expr),
    While {
        cond: Expr,
        body: Block,
    },
    Loop {
        body: Block,
    },
    Unsafe {
        body: Block,
    },
    For {
        name: String,
        at: Span,
        start: Expr,
        end: Expr,
        inclusive: bool,
        body: Block,
    },
    ForIn {
        pat: Pat,
        iter: Expr,
        body: Block,
    },
    Break,
    Continue,
    If {
        cond: Expr,
        then: Block,
        els: Option<Else>,
    },
    Assign {
        place: Expr,
        op: AssignOp,
        expr: Expr,
    },
    Select {
        arms: Vec<SelectArm>,
    },
    Expr(Expr),
}

#[derive(Clone, Debug)]
pub struct SelectArm {
    pub span: Span,
    pub kind: SelectArmKind,
    pub body: Block,
}

#[derive(Clone, Debug)]
pub enum SelectArmKind {
    Recv {
        ident: String,
        at: Span,
        channel: Expr,
    },
    Timeout(Expr),
}

#[derive(Clone, Debug)]
pub enum Else {
    Block(Block),
    If(Box<Stmt>),
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub id: u32,
    pub span: Span,
    pub kind: ExprKind,
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    Path(Path),
    Unary {
        op: UnOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
        arg_names: Vec<Option<String>>,
    },
    Field {
        expr: Box<Expr>,
        name: String,
        at: Span,
    },
    Index {
        expr: Box<Expr>,
        index: Box<Expr>,
    },
    Cast {
        expr: Box<Expr>,
        ty: Type,
    },
    Try(Box<Expr>),
    Struct {
        path: Path,
        fields: Vec<(String, Expr)>,
    },
    Match {
        expr: Box<Expr>,
        arms: Vec<Arm>,
    },
    If(Box<Stmt>),
    Closure {
        movable: bool,
        params: Vec<(String, Option<Type>, Span)>,
        body: Box<Expr>,
    },
    Tuple(Vec<Expr>),
    Map(Vec<(Expr, Expr)>),
    Coalesce {
        left: Box<Expr>,
        right: Box<Expr>,
    },
    List(Vec<Expr>),
    Repeat {
        value: Box<Expr>,
        count: Box<Expr>,
    },
    Let {
        pat: Box<Pat>,
        expr: Box<Expr>,
    },
    Range {
        start: Box<Expr>,
        end: Box<Expr>,
        inclusive: bool,
    },
    Interp(Vec<InterpPart>),
}

#[derive(Clone, Debug)]
pub enum InterpPart {
    Lit(String),
    Hole(Expr),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignOp {
    Eq,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    And,
    Or,
    Shl,
    Shr,
    BitXor,
}

#[derive(Clone, Debug)]
pub struct Arm {
    pub pat: Pat,
    pub expr: Expr,
    pub span: Span,
    pub guard: Option<Expr>,
    pub block: Option<Block>,
}

#[derive(Clone, Debug)]
pub enum Pat {
    Wild,
    Lit(Expr),
    Bind(String, Span),
    Variant {
        name: String,
        fields: Vec<Pat>,
        span: Span,
    },
    Tuple(Vec<Pat>, Span),
}
