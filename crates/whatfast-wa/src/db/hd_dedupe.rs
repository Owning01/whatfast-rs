//! El hijo de la subida en alta definicion: el mensaje que llega despues del
//! original y lo completa.

use super::*;

impl Store {
    /// Folds the child half of an HD upload into the message it belongs to.
    ///
    /// The child is not a message: its file replaces the one of the parent
    /// when the parent has not been downloaded yet, and it is thrown away
    /// when the parent already plays a file from the disk. An orphan child,
    /// the one whose parent never arrived, becomes a message of its own.
    pub fn adopt_hd_child(&self, child: &MessageRow) -> rusqlite::Result<HdChild> {
        let Some(dual) = stored_dual_upload(child) else {
            return Ok(HdChild::Orphan);
        };
        self.write(|conn| adopt_hd_child_in(conn, &child.chat_jid, &dual, child))
    }
}
