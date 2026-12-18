#[derive(Clone, Default)]
pub struct Node {
    pub name: Box<str>,
    pub size: u64,
    // Keep the actual allocation even when a hard link earns no map area.
    pub allocated: u64,
    #[allow(dead_code)]
    pub logical: u64,
    #[allow(dead_code)]
    pub attributes: u32,
    pub modified: i64,
    pub files: u64,
    pub dir: usize,
    pub identity: u64,
}
#[derive(Default)]
pub struct Branch {
    pub fully_enumerated: bool,
    pub parent: Option<(usize, usize)>,
    pub nodes: Vec<Node>,
}
