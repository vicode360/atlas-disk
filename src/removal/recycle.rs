//! IFileOperation::DeleteItem takes an IShellItem, not our validated handle.
//! PreDeleteItem is the last veto, not a guarantee: allowing the Shell to
//! rename the leaf requires releasing the no-delete share. Do not trade a
//! path substitution race for a misleadingly successful Recycle Bin action.
pub fn unavailable() -> &'static str {
    crate::lang::tr(
        "Windows cannot guarantee this item will stay the same while it moves to the Recycle Bin. Atlas stopped. Nothing was deleted. Use File Explorer to review the item.",
        "O Windows não garante que o item continue sendo o mesmo até chegar à Lixeira. O Atlas interrompeu a operação. Nada foi excluído. Confira o item pelo Explorador de Arquivos.",
    )
}
