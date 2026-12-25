//! A small web server for trying a dataset in a browser during development.

mod http;
mod range;
mod site;

use std::io::{self, BufReader, BufWriter, ErrorKind};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Args;
use tapetiles_core::layout::MANIFEST_FILE;
use tapetiles_read::Dataset;

use http::{Reply, Request};
use site::Site;

/// How long a connection may do nothing.
const IDLE_LIMIT: Duration = Duration::from_secs(60);

/// Serve a dataset over HTTP for local development
///
/// Any web page open in a browser on this computer can read the dataset while this runs.
#[derive(Debug, Args)]
pub struct ServeArgs {
    /// Dataset folder
    #[arg(value_name = "FOLDER")]
    folder: PathBuf,
    /// Port to listen on, or 0 for any free one
    #[arg(long, default_value_t = 8080)]
    port: u16,
    /// Address to listen on
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
}

pub fn run(args: &ServeArgs) -> Result<()> {
    let site = Site::new(&Dataset::open(&args.folder)?)?;
    let listener = TcpListener::bind((args.host.as_str(), args.port))
        .with_context(|| format!("cannot listen on {} port {}", args.host, args.port))?;
    let address = listener.local_addr()?;
    if !address.ip().is_loopback() {
        eprintln!("Warning: other computers can reach this server and read the dataset");
    }
    crate::print(&format!("Serving http://{address}/{MANIFEST_FILE}\n"))?;
    listen(&listener, &Arc::new(site))
}

/// Gives each connection its own thread, so a stalled one cannot hold up others.
fn listen(listener: &TcpListener, site: &Arc<Site>) -> ! {
    loop {
        let started = listener.accept().and_then(|(stream, _)| {
            let site = Arc::clone(site);
            thread::Builder::new().spawn(move || converse(&stream, &site))
        });
        if let Err(error) = started {
            eprintln!("A connection failed: {error}");
            // Too many open files or threads. Some will close soon.
            thread::sleep(Duration::from_millis(100));
        }
    }
}

fn converse(stream: &TcpStream, site: &Site) {
    if let Err(error) = answer_all(stream, site) {
        // Browsers hang up whenever they no longer need an answer.
        let is_gone = matches!(
            error.kind(),
            ErrorKind::BrokenPipe
                | ErrorKind::ConnectionAborted
                | ErrorKind::ConnectionReset
                | ErrorKind::TimedOut
                | ErrorKind::WouldBlock
        );
        if !is_gone {
            eprintln!("A request failed: {error}");
        }
    }
}

fn answer_all(stream: &TcpStream, site: &Site) -> io::Result<()> {
    stream.set_read_timeout(Some(IDLE_LIMIT))?;
    stream.set_write_timeout(Some(IDLE_LIMIT))?;
    stream.set_nodelay(true)?;
    let mut input = BufReader::new(stream);
    let mut output = BufWriter::new(stream);
    loop {
        let request = match Request::read(&mut input) {
            Ok(Some(request)) => request,
            Ok(None) => return Ok(()),
            Err(error) if error.kind() == ErrorKind::InvalidData => {
                let reply = Reply::text("400 Bad Request", "This is not an HTTP/1.1 request\n");
                return reply.with("Connection", "close").send(&mut output);
            }
            Err(error) => return Err(error),
        };
        let mut reply = site.reply(&request);
        if request.is_last() {
            reply = reply.with("Connection", "close");
        }
        if request.method == "HEAD" {
            reply.body = None;
        }
        reply.send(&mut output)?;
        if request.is_last() {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests;
