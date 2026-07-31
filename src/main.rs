use std::path::PathBuf;

use crate::{domain::Credentials, network::RequestManager};

mod domain;
mod network;

#[tokio::main]
async fn main() {
    let year = 0;
    let number = 0;
    let username = "place holder";
    let password = "p1ac3h01d3r";

    let rm = RequestManager::new(Credentials {
        username: username.to_string(),
        password: password.to_string(),
    })
    .await
    .unwrap();

    let doc_id = rm.find_doc_id(year, number).await.unwrap();
    let attachments = rm.find_doc_attachments(doc_id).await.unwrap();
    let path = PathBuf::from(format!("{year}_{number}"));
    if !path.is_dir() {
        std::fs::create_dir(&path).unwrap();
    }
    rm.download_attachments(&path, &attachments).await.unwrap();
}
