use std::path::Path;

use crate::{DocumentIdentifier, domain::*};
use futures_util::{StreamExt, future::join_all};
use indicatif::ProgressBar;
use reqwest::{Client, Response, StatusCode};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;

const BASE_URL_TEMPLATE: &str = "https://{organization}.sicraweb.maggioli.cloud/";
const LOGIN_SUFFIX: &str = "client/services/aut_web/api/session/login/";
const PROT_SEARCH_SUFFIX: &str = "client/services/doc_web/api/documenti/ricerca/";
const DET_SEARCH_SUFFIX: &str = "client/services/dlb_web/api/ricercaDetermine/grid/";
const DEL_SEARCH_SUFFIX: &str = "client/services/dlb_web/api/ricercaVerbali/grid/";
const ATTACHMENTS_SUFFIX: &str = "client/services/doc_web/api/core/collegati/readMaster";
const TICKET_SUFFIX: &str = "client/services/rep_web/api/fileUtils/generateDownloadTicket/";
const DOWNLOAD_SUFFIX: &str = "client/services/rep_web/api/fileUtils/download/";

#[derive(Debug, Serialize)]
struct LoginPost {
    username: String,
    password: String,
    alias: String,
}

#[derive(Debug, Serialize)]
struct ProtSearchPost {
    #[serde(rename = "numProtIni")]
    num_prot_ini: DocNumber,
    #[serde(rename = "numProtFin")]
    num_prot_fin: DocNumber,
    #[serde(rename = "annoProt")]
    anno_prot: Year,
}

impl ProtSearchPost {
    fn from(doc_id: &DocumentIdentifier) -> Self {
        Self {
            num_prot_ini: doc_id.number,
            num_prot_fin: doc_id.number,
            anno_prot: doc_id.year,
        }
    }
}

#[derive(Debug, Serialize)]
struct DetSearchPost {
    #[serde(rename = "numGenIni")]
    num_gen_ini: DocNumber,
    #[serde(rename = "numGenFin")]
    num_gen_fin: DocNumber,
    #[serde(rename = "annoGen")]
    anno_gen: Year,
    #[serde(rename = "tipoAtto")]
    tipo_atto: u8,
    #[serde(rename = "take")]
    take: u8,
    #[serde(rename = "skip")]
    skip: u8,
}

impl DetSearchPost {
    fn from(doc_id: &DocumentIdentifier) -> Self {
        Self {
            num_gen_ini: doc_id.number,
            num_gen_fin: doc_id.number,
            anno_gen: doc_id.year,
            tipo_atto: 3,
            take: 1,
            skip: 0,
        }
    }
}

#[derive(Debug, Serialize)]
struct DelSearchPost {
    #[serde(rename = "numGenIni")]
    num_gen_ini: DocNumber,
    #[serde(rename = "numGenFin")]
    num_gen_fin: DocNumber,
    #[serde(rename = "annoNumGenerale")]
    anno_gen: Year,
    #[serde(rename = "tipoAtto")]
    tipo_atto: u8,
    #[serde(rename = "take")]
    take: u8,
    #[serde(rename = "skip")]
    skip: u8,
}

impl DelSearchPost {
    fn from_dlg(doc_id: &DocumentIdentifier) -> Self {
        Self {
            num_gen_ini: doc_id.number,
            num_gen_fin: doc_id.number,
            anno_gen: doc_id.year,
            tipo_atto: 2,
            take: 1,
            skip: 0,
        }
    }
    fn from_dlc(doc_id: &DocumentIdentifier) -> Self {
        Self {
            num_gen_ini: doc_id.number,
            num_gen_fin: doc_id.number,
            anno_gen: doc_id.year,
            tipo_atto: 1,
            take: 1,
            skip: 0,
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
    base_url: String,
}

impl RequestManager {
    pub async fn login(
        username: String,
        password: String,
        organization: String,
    ) -> Result<Self, SicraError> {
        let client = reqwest::Client::new();
        let body = LoginPost {
            username,
            password,
            alias: format!("{organization}_web"),
        };
        let base_url = BASE_URL_TEMPLATE.replace("{organization}", &organization);
        let response = client
            .post(base_url.clone() + LOGIN_SUFFIX)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .body(serde_json::to_string(&body)?)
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
        Ok(Self {
            client,
            token,
            base_url,
        })
    }

    pub async fn from_token(token: String, organization: String) -> Result<Self, SicraError> {
        let client = reqwest::Client::new();
        let base_url = BASE_URL_TEMPLATE.replace("{organization}", &organization);
        Ok(Self {
            client,
            token,
            base_url,
        })
    }

    async fn post(&self, url: String, body: String) -> Result<Response, reqwest::Error> {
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
        url: String,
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

    pub async fn find_prot_doc_id(&self, ident: &DocumentIdentifier) -> Result<DocId, SicraError> {
        let response = self
            .post(
                self.base_url.clone() + PROT_SEARCH_SUFFIX,
                serde_json::to_string(&ProtSearchPost::from(ident))?,
            )
            .await?;

        parse_response(response).await
    }

    pub async fn find_det_doc_id(&self, ident: &DocumentIdentifier) -> Result<DocId, SicraError> {
        let response = self
            .post(
                self.base_url.clone() + DET_SEARCH_SUFFIX,
                serde_json::to_string(&DetSearchPost::from(ident))?,
            )
            .await?;

        parse_response(response).await
    }
    async fn find_del_doc_id<T: ?Sized + Serialize>(&self, ident: &T) -> Result<DocId, SicraError> {
        let response = self
            .post(
                self.base_url.clone() + DEL_SEARCH_SUFFIX,
                serde_json::to_string(ident)?,
            )
            .await?;

        parse_response(response).await
    }
    pub async fn find_dlc_doc_id(&self, ident: &DocumentIdentifier) -> Result<DocId, SicraError> {
        let body = DelSearchPost::from_dlc(ident);
        self.find_del_doc_id(&body).await
    }
    pub async fn find_dlg_doc_id(&self, ident: &DocumentIdentifier) -> Result<DocId, SicraError> {
        let body = DelSearchPost::from_dlg(ident);
        self.find_del_doc_id(&body).await
    }

    pub async fn find_doc_attachments(
        &self,
        doc_id: DocId,
        class: &str,
    ) -> Result<Vec<Attachment>, SicraError> {
        let response = self
            .get(
                self.base_url.clone() + ATTACHMENTS_SUFFIX,
                Some(&[
                    ("ownerClassName", class),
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
            "{prefix:30!} [{bar:40.green/white}] {bytes:>8}/{total_bytes:8}",
        )
        .expect("template should be valid");
        let mut handles = Vec::with_capacity(attachments.len());

        for att in attachments {
            let pb = mp.add(ProgressBar::new(att.document_size));
            pb.set_style(style.clone());
            pb.set_prefix(att.document_name.clone());
            handles.push(self.download_attachment(path, att, pb));
        }

        join_all(handles).await;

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
        let ticket_response = self
            .post(
                self.base_url.clone() + TICKET_SUFFIX,
                format!("{{\"pkid\":{pkid}}}"),
            )
            .await?;
        let DownloadTicket { ticket }: DownloadTicket =
            serde_json::from_str(&ticket_response.text().await?)?;
        let url = format!("{}{ticket}", self.base_url.clone() + DOWNLOAD_SUFFIX);
        let file_response = self.get::<()>(url, None).await?;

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

    pub fn print_token(&self) {
        println!("{}", self.token);
    }
}
async fn parse_response(response: Response) -> Result<DocNumber, SicraError> {
    let items: Vec<SearchResponseItem> = serde_json::from_str(&response.text().await?)?;

    if items.len() > 1 {
        return Err(SicraError::MultipleResults);
    }

    let Some(item) = items.first() else {
        return Err(SicraError::NoResults);
    };

    Ok(item.pkid)
}
