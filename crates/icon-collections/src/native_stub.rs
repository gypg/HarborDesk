use std::path::Path;
pub fn run(_root: Option<&Path>) -> Result<(), String> {
    Err("图标收纳原生宿主需要 Windows".into())
}
pub fn hidden_check(_root: &Path) -> Result<usize, String> {
    Err("原生控件检查需要 Windows".into())
}
