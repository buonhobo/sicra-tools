use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

pub type Year = u16;
pub type ProtNumber = u32;
pub type DocId = u32;
pub type DocSize = u64;

#[derive(Debug, Deserialize)]
pub struct Attachment {
    #[serde(rename = "documentName")]
    pub document_name: String,
    #[serde(rename = "documentSize")]
    pub document_size: DocSize,
    #[serde(rename = "pkid")]
    pub doc_id: DocId,
}
