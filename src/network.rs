use std::path::Path;

use crate::domain::*;
use const_format::concatcp;
use futures_util::{StreamExt, future::join_all};
use indicatif::ProgressBar;
use reqwest::{Client, Response, StatusCode};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;

const ORGANIZATION:&str = "placeholder";
const DOMAIN: &str = concatcp!(ORGANIZATION,".sicraweb.maggioli.cloud");
const BASE_URL: &str = concatcp!("https://", DOMAIN, "/");
const LOGIN: &str = concatcp!(BASE_URL, "client/services/aut_web/api/session/login/");
const SEARCH: &str = concatcp!(BASE_URL, "client/services/doc_web/api/documenti/ricerca/");
const ATTACHMENTS: &str = concatcp!(
    BASE_URL,
    "client/services/doc_web/api/core/collegati/readMaster"
);
const TICKET: &str = concatcp!(
    BASE_URL,
    "client/services/rep_web/api/fileUtils/generateDownloadTicket/"
);
const DOWNLOAD: &str = concatcp!(BASE_URL, "client/services/rep_web/api/fileUtils/download/");

#[derive(Debug, Serialize)]
struct LoginPost {
    #[serde(flatten)]
    credentials: Credentials,
    alias: String,
}

impl From<Credentials> for LoginPost {
    fn from(value: Credentials) -> Self {
        let domain = DOMAIN
            .split('.')
            .next()
            .expect("Domain name needs to have at least a dot...");
        LoginPost {
            credentials: value,
            alias: format!("{domain}_web"),
        }
    }
}

#[derive(Debug, Serialize)]
struct SearchPost {
    #[serde(rename = "numProtIni")]
    num_prot_ini: ProtNumber,
    #[serde(rename = "numProtFin")]
    num_prot_fin: ProtNumber,
    #[serde(rename = "annoProt")]
    anno_prot: Year,
}

impl SearchPost {
    fn from(year: Year, prot_num: ProtNumber) -> Self {
        Self {
            num_prot_ini: prot_num,
            num_prot_fin: prot_num,
            anno_prot: year,
        }
    }
}

#[derive(Debug, Deserialize)]
struct SearchResponseItem {
    pkid: DocId,
}

#[derive(Debug, Deserialize)]
struct AttachmentResponse {
    value: AttachmentResponseValue,
}

#[derive(Debug, Deserialize)]
struct AttachmentResponseValue {
    details: Vec<AttachmentResponseDetails>,
}

#[derive(Debug, Deserialize)]
struct AttachmentResponseDetails {
    #[serde(rename = "repDocument")]
    rep_document: Attachment,
}

type Ticket = String;
#[derive(Debug, Deserialize)]
struct DownloadTicket {
    #[serde(rename = "jwtToken")]
    ticket: Ticket,
}

#[derive(Debug, thiserror::Error)]
pub enum SicraError {
    #[error("Serialization failed: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error("Request failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("Authentication failed ({0}) with message {1}")]
    FailedAuth(StatusCode, String),
    #[error("Could not find the specified document")]
    NoResults,
    #[error("Found multiple results for the specified document")]
    MultipleResults,
    #[error("There was an io error: {0}")]
    IO(#[from] tokio::io::Error),
}

pub struct RequestManager {
    client: Client,
    token: String,
}

impl RequestManager {
    pub async fn new(creds: Credentials) -> Result<Self, SicraError> {
        let client = reqwest::Client::new();
        let response = client
            .post(LOGIN)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .body(serde_json::to_string(&LoginPost::from(creds))?)
            .send()
            .await?;
        let token = response
            .headers()
            .get("mgg-token")
            .ok_or(SicraError::FailedAuth(
                response.status(),
                response
                    .headers()
                    .get("Cause-Phrase")
                    .map(|v| {
                        v.to_str()
                            .expect("cause phrase should be a valid string")
                            .to_string()
                    })
                    .unwrap_or("None".to_string()),
            ))?
            .to_str()
            .expect("token should be a valid string")
            .to_owned();
        Ok(Self { client, token })
    }

    async fn post(&self, url: &str, body: String) -> Result<Response, reqwest::Error> {
        self.client
            .post(url)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .bearer_auth(&self.token)
            .body(body)
            .send()
            .await
    }

    async fn get<T: Serialize + ?Sized>(
        &self,
        url: &str,
        query: Option<&T>,
    ) -> Result<Response, reqwest::Error> {
        let partial_req = self
            .client
            .get(url)
            .header("Accept", "application/json, */*")
            .bearer_auth(&self.token);
        let complete_req = match query {
            Some(q) => partial_req.query(q),
            None => partial_req,
        };
        complete_req.send().await
    }

    pub async fn find_doc_id(
        &self,
        year: Year,
        prot_number: ProtNumber,
    ) -> Result<DocId, SicraError> {
        let response = self
            .post(
                SEARCH,
                serde_json::to_string(&SearchPost::from(year, prot_number))?,
            )
            .await?;

        let items: Vec<SearchResponseItem> = serde_json::from_str(&response.text().await?)?;

        if items.len() > 1 {
            return Err(SicraError::MultipleResults);
        }

        let Some(item) = items.first() else {
            return Err(SicraError::NoResults);
        };

        Ok(item.pkid)
    }

    pub async fn find_doc_attachments(&self, doc_id: DocId) -> Result<Vec<Attachment>, SicraError> {
        let response = self
            .get(
                ATTACHMENTS,
                Some(&[
                    (
                        "ownerClassName",
                        "it.saga.library.gestioneDocumentale.flows.DocDACDocumenti",
                    ),
                    ("contesto", "D"),
                    ("ownerId", doc_id.to_string().as_str()),
                ]),
            )
            .await?;

        let parsed: AttachmentResponse = serde_json::from_str(&response.text().await?)?;
        return Ok(parsed
            .value
            .details
            .into_iter()
            .map(|a| a.rep_document)
            .collect());
    }

    pub async fn download_attachments(
        &self,
        path: &Path,
        attachments: &[Attachment],
    ) -> Result<(), SicraError> {
        let mp = indicatif::MultiProgress::new();
        let style = indicatif::ProgressStyle::with_template(
            "{prefix:30!} [{bar:40.green/white}] {bytes:>8}/{total_bytes:8} {percent:>3}% ETA {eta}",
        )
        .expect("template should be valid");
        let mut handles = Vec::with_capacity(attachments.len());

        // println!("About to download these files:");
        for att in attachments {
            // println!(
            //     "{} of size {} MiB",
            //     att.document_name,
            //     (att.document_size as f64 / 1024.0) / 1024.0
            // );
            let pb = mp.add(ProgressBar::new(att.document_size));
            pb.set_style(style.clone());
            pb.set_prefix(att.document_name.clone());
            handles.push(self.download_attachment(path, att, pb));
        }
        // println!("Proceed? (Y/n)");
        // std::io::stdout().flush()?;

        // let mut input = String::new();

        // std::io::stdin().read_line(&mut input)?;

        // let proceed = match input.trim().to_lowercase().as_str() {
        //     "" | "y" | "yes" => true,
        //     "n" | "no" => false,
        //     _ => true,
        // };

        // if proceed {
        join_all(handles).await;
        // }

        Ok(())
    }

    async fn download_attachment(
        &self,
        path: &Path,
        attachment: &Attachment,
        pb: ProgressBar,
    ) -> Result<(), SicraError> {
        let Attachment {
            document_name,
            document_size: _,
            doc_id: pkid,
        } = attachment;
        let ticket_response = self.post(TICKET, format!("{{\"pkid\":{pkid}}}")).await?;
        let DownloadTicket { ticket }: DownloadTicket =
            serde_json::from_str(&ticket_response.text().await?)?;
        let url = format!("{DOWNLOAD}{ticket}");
        let file_response = self.get::<()>(&url, None).await?;

        let mut file = tokio::fs::File::create(path.join(document_name)).await?;
        let mut stream = file_response.bytes_stream();

        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            file.write_all(&chunk).await?;
            pb.inc(chunk.len() as u64);
        }
        pb.finish_with_message("done");
        Ok(())
    }
}
