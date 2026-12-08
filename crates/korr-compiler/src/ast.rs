//! Syntax tree. Expression ids are unique so types can be stored beside the tree.

// ============================================================================
//  SOURCE LOCATIONS & PROGRAM ROOT — spans and top-level item dispatch
// ============================================================================

// 1-based line and column, matching editor conventions (no byte-offset math here).
#[derive(Clone, Copy, Debug)]
pub struct Span {
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Debug)]
pub struct Program {
    pub items: Vec<Item>,
}

// Every top-level declaration that can live at module scope.
#[derive(Clone, Debug)]
pub enum Item {
    Fn(FnItem),
    Struct(StructItem),
    Enum(EnumItem),
    Trait(TraitItem),
    Const(ConstItem),
    Static(StaticItem),
    Impl(ImplItem),
    Extern(ExternItem),
    Mod(ModItem),
    Use(UseItem),
}

// ============================================================================
//  TOP-LEVEL ITEMS — functions, types, traits, impls, modules, and FFI
// ============================================================================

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
pub struct StaticItem {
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
    // `(type_param, [trait_bounds])` — kept parallel to `generics` for simplicity.
    pub generic_bounds: Vec<(String, Vec<String>)>,
    pub params: Vec<Param>,
    pub ret: Option<Type>,
    // `None` for trait method signatures and `extern` declarations.
    pub body: Option<Block>,
    pub span: Span,
    pub name_span: Span,
}

// Korr's parameter passing modes: read-only borrow, exclusive write borrow, or move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    R,
    W,
    Own,
}

impl Mode {
    // Parse a mode keyword from source text; `None` lets callers default to `R`.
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

// ============================================================================
//  TYPE EXPRESSIONS & PATHS — surface syntax for types before resolution
// ============================================================================

#[derive(Clone, Debug)]
pub struct Type {
    pub span: Span,
    pub kind: TypeKind,
}

#[derive(Clone, Debug)]
pub enum TypeKind {
    Path(Path, Vec<Type>),
    // Error union `T ! E` — Korr's answer to `Result<T, E>` without the angle-bracket tax.
    Bang(Box<Type>, Box<Type>),
    // Anonymous sum type `A | B | C`.
    Union(Vec<Type>),
    Tuple(Vec<Type>),
    Array(Box<Type>, usize),
    Fn { params: Vec<Type>, ret: Box<Type> },
    Dyn(String),
    Ptr { mutable: bool, inner: Box<Type> },
}

#[derive(Clone, Debug)]
pub struct Path {
    pub span: Span,
    pub segs: Vec<Seg>,
}

// One `foo` or `foo[T, U]` hop in a qualified path.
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

// ============================================================================
//  STATEMENTS & CONTROL FLOW — blocks, bindings, loops, and `select`
// ============================================================================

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
        ty: Option<Type>,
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
    // Numeric range loop `for i in a..b` (or `..=b`); general iterators hit `ForIn`.
    For {
        name: String,
        at: Span,
        start: Expr,
        end: Expr,
        inclusive: bool,
        parallel: Option<Option<Expr>>,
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

// `else if` chains nest a `Stmt::If` directly rather than flattening into a list.
#[derive(Clone, Debug)]
pub enum Else {
    Block(Block),
    If(Box<Stmt>),
}

// ============================================================================
//  EXPRESSIONS — value-producing nodes with side-table IDs
// ============================================================================

#[derive(Clone, Debug)]
pub struct Expr {
    // Unique ID assigned during parsing; `check` indexes its type table by this.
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
        // Parallel to `args`; `Some(name)` for keyword arguments.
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
    // Postfix `?` error propagation.
    Try(Box<Expr>),
    Struct {
        path: Path,
        fields: Vec<(String, Expr)>,
        base: Option<Box<Expr>>,
    },
    Match {
        expr: Box<Expr>,
        arms: Vec<Arm>,
    },
    // Expression-form `if` wraps the same `StmtKind::If` node as statement-form `if`.
    If(Box<Stmt>),
    Closure {
        movable: bool,
        params: Vec<(String, Option<Type>, Span)>,
        body: Box<Expr>,
    },
    Tuple(Vec<Expr>),
    Map(Vec<(Expr, Expr)>),
    // Null/error coalescing `a ?? b`.
    Coalesce {
        left: Box<Expr>,
        right: Box<Expr>,
    },
    List(Vec<Expr>),
    // List comprehension `[expr for pat in iter]` / `[expr for pat in iter if cond]`.
    ListComp {
        expr: Box<Expr>,
        pat: Box<Pat>,
        iter: Box<Expr>,
        cond: Option<Box<Expr>>,
    },
    // Array/list repeat literal `[val; count]`.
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

// ============================================================================
//  OPERATORS & PATTERNS — assignment, unary/binary ops, and destructuring
// ============================================================================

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
    Or(Vec<Pat>),
    Range {
        start: i64,
        end: i64,
        inclusive: bool,
    },
    Struct {
        path: Vec<String>,
        fields: Vec<(String, Option<Pat>)>,
        rest: bool,
    },
}
