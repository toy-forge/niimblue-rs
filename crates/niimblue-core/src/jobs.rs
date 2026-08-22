//! Print job queue.
//!
//! All print requests (UI or HTTP API) funnel through a single worker task
//! that rasterizes the content and calls the printer core — one job at a
//! time, like the reference `printQueue`. Job state is shared via
//! [`SharedJob`] so the UI and the HTTP API can poll it.

use std::collections::VecDeque;
use std::sync::Arc;

use parking_lot::RwLock;

use crate::error::{Error, Result};
use crate::image::{self, Content, LabelSpec, RasterOptions, raster};
use crate::model::{Job, JobStatus, PrintParams};
use crate::printer::{model_meta, task::PrintTaskKind};

/// A print job request coming from the UI or the HTTP API.
#[derive(Debug, Clone)]
pub struct PrintRequest {
    pub content: Content,
    /// Printer-side parameters (density / speed / quantity...).
    pub params: PrintParams,
    /// Label geometry + resolution the content is rendered at.
    pub spec: LabelSpec,
}

/// Shared job record (readable from any thread).
pub struct SharedJob {
    job: RwLock<Job>,
}

impl SharedJob {
    fn new(id: String, quantity: u32) -> Self {
        Self {
            job: RwLock::new(Job::new(id, quantity)),
        }
    }

    pub fn snapshot(&self) -> Job {
        self.job.read().clone()
    }
}

pub enum JobCommand {
    Enqueue {
        request: PrintRequest,
        reply: tokio::sync::oneshot::Sender<String>,
    },
    Cancel {
        id: String,
    },
}

/// Cloneable handle to the job queue.
#[derive(Clone)]
pub struct JobQueue {
    tx: tokio::sync::mpsc::UnboundedSender<JobCommand>,
    jobs: Arc<RwLock<Vec<Arc<SharedJob>>>>,
}

impl JobQueue {
    /// Enqueue a print request; returns the job id immediately.
    pub async fn enqueue(&self, request: PrintRequest) -> Result<String> {
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
        self.tx
            .send(JobCommand::Enqueue {
                request,
                reply: reply_tx,
            })
            .map_err(|_| Error::Internal("job worker stopped".into()))?;
        reply_rx
            .await
            .map_err(|_| Error::Internal("job worker stopped".into()))
    }

    pub fn cancel(&self, id: &str) {
        let _ = self.tx.send(JobCommand::Cancel { id: id.to_string() });
    }

    pub fn get(&self, id: &str) -> Option<Arc<SharedJob>> {
        self.jobs
            .read()
            .iter()
            .find(|j| j.snapshot().id == id)
            .cloned()
    }

    /// All jobs, newest first.
    pub fn list(&self) -> Vec<Job> {
        let mut jobs: Vec<Job> = self.jobs.read().iter().map(|j| j.snapshot()).collect();
        jobs.sort_by_key(|j| std::cmp::Reverse(j.created_at));
        jobs
    }

    /// Spawn the worker on the given tokio runtime.
    pub fn spawn(
        runtime: &tokio::runtime::Handle,
        printer: crate::printer::PrinterHandle,
        status: crate::printer::core::SharedStatus,
    ) -> JobQueue {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let jobs = Arc::new(RwLock::new(Vec::<Arc<SharedJob>>::new()));
        let worker_jobs = jobs.clone();
        let runtime = runtime.clone();

        runtime.clone().spawn(async move {
            let mut queue: VecDeque<(Arc<SharedJob>, PrintRequest)> = VecDeque::new();
            let mut current: Option<tokio::task::JoinHandle<Result<()>>> = None;

            loop {
                // Drain the queue while no job is running (serial printing).
                while current.is_none() {
                    let Some((job, request)) = queue.pop_front() else { break };
                    let printer = printer.clone();
                    let status = status.clone();
                    current = Some(runtime.spawn(execute(job, request, printer, status)));
                }

                match current.as_mut() {
                    Some(handle) => {
                        tokio::select! {
                            cmd = rx.recv() => {
                                match cmd {
                                    Some(JobCommand::Cancel { id }) => {
                                        cancel_job(&worker_jobs, &id, &printer, true).await;
                                    }
                                    Some(JobCommand::Enqueue { request, reply }) => {
                                        let shared = Arc::new(SharedJob::new(queue_id(), request.params.quantity));
                                        let _ = reply.send(shared.snapshot().id.clone());
                                        worker_jobs.write().push(shared.clone());
                                        queue.push_back((shared, request));
                                    }
                                    None => {
                                        printer.cancel().await;
                                        break;
                                    }
                                }
                            }
                            outcome = handle => {
                                current = None;
                                if let Err(err) = outcome {
                                    log::warn!("job task join error: {err}");
                                }
                            }
                        }
                    }
                    None => {
                        match rx.recv().await {
                            Some(JobCommand::Enqueue { request, reply }) => {
                                let shared = Arc::new(SharedJob::new(queue_id(), request.params.quantity));
                                let _ = reply.send(shared.snapshot().id.clone());
                                worker_jobs.write().push(shared.clone());
                                queue.push_back((shared, request));
                            }
                            Some(JobCommand::Cancel { id }) => {
                                cancel_job(&worker_jobs, &id, &printer, false).await;
                            }
                            None => {
                                printer.cancel().await;
                                break;
                            }
                        }
                    }
                }
            }
            {
                let jobs = worker_jobs.write();
                for job in jobs.iter() {
                    let mut j = job.job.write();
                    if !j.status.is_terminal() {
                        j.status = JobStatus::Failed;
                        j.error = Some("app shutting down".into());
                        j.finished_at = Some(crate::model::now_unix());
                    }
                }
            }
        });
        JobQueue { tx, jobs }
    }
}

/// Cancel a job; when it is the one currently printing, the printer core is
/// asked to abort so the worker unblocks.
async fn cancel_job(
    jobs: &parking_lot::RwLock<Vec<Arc<SharedJob>>>,
    id: &str,
    printer: &crate::printer::PrinterHandle,
    may_be_running: bool,
) {
    // Clone the Arc while holding the read lock, then drop the guard before
    // any await so the future stays `Send`.
    let Some(job) = jobs.read().iter().find(|j| j.snapshot().id == id).cloned() else {
        return;
    };
    let was_printing = {
        let mut j = job.job.write();
        if j.status.is_terminal() {
            return;
        }
        let was_printing = j.status == JobStatus::Printing;
        j.status = JobStatus::Cancelled;
        j.finished_at = Some(crate::model::now_unix());
        was_printing
    };
    if was_printing && may_be_running {
        printer.cancel().await;
        log::info!("cancel requested for printing job {id}");
    }
}

fn queue_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Run one job to completion: rasterize → print.
async fn execute(
    job: Arc<SharedJob>,
    request: PrintRequest,
    printer: crate::printer::PrinterHandle,
    status: crate::printer::core::SharedStatus,
) -> Result<()> {
    js_update(&job, |j| {
        j.status = JobStatus::Printing;
        j.started_at = Some(crate::model::now_unix());
        j.progress = 0.02;
    });
    if let Err(err) = run_one(&job, &request, &printer, &status).await {
        js_update(&job, |j| {
            if !j.status.is_terminal() {
                *j = j.clone().fail(err);
                j.progress = 1.0;
            }
        });
    }
    Ok(())
}

async fn run_one(
    job: &Arc<SharedJob>,
    request: &PrintRequest,
    printer: &crate::printer::PrinterHandle,
    status: &crate::printer::core::SharedStatus,
) -> Result<()> {
    // A job cancelled while still queued must not start printing.
    if job.snapshot().status.is_terminal() {
        return Ok(());
    }

    // Clamp density to the connected model's supported range.
    let device = status.read().clone();
    let model = device
        .info
        .model_id
        .map(model_meta::find_model)
        .unwrap_or(&model_meta::FALLBACK_META);
    let density = request
        .params
        .density
        .clamp(model.density_min, model.density_max);

    // B21-family tasks interleave check lines every 200 rows; the protocol
    // version only changes task choice for models that never need check
    // lines, so None (classic) is a safe default for the encode decision.
    let task = device
        .info
        .model_id
        .map(|id| model_meta::print_task_for(id, None));
    let check = match task {
        Some(PrintTaskKind::B21V1) | Some(PrintTaskKind::B21L2B) => raster::CheckMode::Row,
        _ => raster::CheckMode::None,
    };

    let options = RasterOptions {
        post_process: request.params.post_process,
        ..Default::default()
    };
    let image = image::rasterize(&request.content, &request.spec, check, &options)?;

    let quantity = request.params.quantity.clamp(1, u16::MAX as u32) as u16;
    printer
        .print(
            image,
            quantity,
            density,
            request.params.speed,
            crate::printer::packet::label_type::WITH_GAPS,
        )
        .await?;

    js_update(job, |j| {
        j.status = JobStatus::Done;
        j.pages_done = j.quantity;
        j.progress = 1.0;
        j.finished_at = Some(crate::model::now_unix());
    });
    Ok(())
}

fn js_update(job: &Arc<SharedJob>, f: impl FnOnce(&mut Job)) {
    let mut j = job.job.write();
    f(&mut j);
}
