use std::path::PathBuf;

use crate::network::{RequestManager, SicraError};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::Serialize;

mod domain;
mod network;

#[derive(Parser, Debug)]
#[command(
    name = "sicra-tools",
    author = "buonhobo",
    version,
    about = "a collection of cli tools for sicra web",
    long_about = None
)]
pub struct Cli {
    #[command(flatten)]
    pub auth: Auth,
    #[arg(long, env = "SICRA_ORGANIZATION")]
    pub organization: String,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    Download(CommandArgs),
    Token,
}

#[derive(Args, Debug)]
pub struct Auth {
    #[arg(long, env = "SICRA_TOKEN")]
    pub token: Option<String>,
    #[command(flatten)]
    pub login: Option<Login>,
}

#[derive(Args, Debug, Serialize)]
pub struct Login {
    #[arg(long, env = "SICRA_USERNAME")]
    pub username: String,
    #[arg(long, env = "SICRA_PASSWORD")]
    pub password: Option<String>,
}

#[derive(ValueEnum, Debug, Clone)]
pub enum DocumentType {
    Prot,
    Det,
    Dlg,
    Dlc,
}

#[derive(Args, Debug)]
pub struct CommandArgs {
    #[command(flatten)]
    doc_id: DocumentIdentifier,
    #[arg(long)]
    pub output_dir: Option<PathBuf>,
}

#[derive(Args, Debug)]
pub struct DocumentIdentifier {
    pub kind: DocumentType,
    pub year: u16,
    pub number: u32,
}

#[tokio::main]
async fn main() {
    let Cli {
        auth,
        command,
        organization,
    } = Cli::parse();

    let request_manager = match auth {
        Auth {
            token: Some(token),
            login: _,
        } => RequestManager::from_token(token, organization)
            .await
            .expect("creating a RequestManager from token should not fail"),
        Auth {
            token: None,
            login: Some(Login { username, password }),
        } => {
            let password = password.unwrap_or_else(|| {
                dialoguer::Password::new()
                    .with_prompt("Sicra password")
                    .interact()
                    .expect("could not get password from user")
            });
            let res = RequestManager::login(username, password, organization)
                .await
                .expect("could not login using provided credentials");
            res
        }
        _ => panic!("No valid authentication given..."),
    };

    command
        .execute(request_manager)
        .await
        .expect("there was an error executing your command");
}

impl Command {
    async fn execute(&self, request_manager: RequestManager) -> Result<(), SicraError> {
        match self {
            Command::Download(command_args) => command_args.execute(request_manager).await?,
            Command::Token => request_manager.print_token(),
        };
        Ok(())
    }
}

impl CommandArgs {
    async fn execute(&self, request_manager: RequestManager) -> Result<(), SicraError> {
        let pkid = match self.doc_id.kind {
            DocumentType::Prot => request_manager.find_prot_doc_id(&self.doc_id).await?,
            DocumentType::Det => request_manager.find_det_doc_id(&self.doc_id).await?,
            DocumentType::Dlg => request_manager.find_dlg_doc_id(&self.doc_id).await?,
            DocumentType::Dlc => request_manager.find_dlc_doc_id(&self.doc_id).await?,
        };

        let class = match self.doc_id.kind {
            DocumentType::Prot => "it.saga.library.gestioneDocumentale.flows.DocDACDocumenti",
            DocumentType::Det | DocumentType::Dlg | DocumentType::Dlc => {
                "it.saga.pubblici.delibere.DlbDACProposta"
            }
        };

        let dir_prefix = match self.doc_id.kind {
            DocumentType::Prot => "prot",
            DocumentType::Det => "det",
            DocumentType::Dlg => "dlg",
            DocumentType::Dlc => "dlc",
        };

        let output_dir = self.output_dir.clone().unwrap_or_default().join(format!(
            "{dir_prefix}_{}_{}",
            self.doc_id.year, self.doc_id.number
        ));

        let attachments = request_manager.find_doc_attachments(pkid, class).await?;
        if !output_dir.is_dir() {
            std::fs::create_dir(&output_dir)?;
        }

        request_manager
            .download_attachments(&output_dir, &attachments)
            .await?;

        Ok(())
    }
}
