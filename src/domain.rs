use serde::Deserialize;

pub type Year = u16;
pub type DocNumber = u32;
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
