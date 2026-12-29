//! Fetch ownership for parser scripts, inserted scripts, and import() in each child.
use super::resources::{ScriptOwner, queue_fetch};
use super::*;
use crate::engine::page::PageResource;
use crate::fetch::{FetchError, FetchRequest, RequestDestination, csp::ScriptSource};

type Job = (NodeId, PageResource, ScriptOwner);

fn module_or_script(
    url: String,
    kind: ScriptKind,
    fetch_options: ScriptFetchOptions,
    script_source: ScriptSource,
) -> PageResource {
    PageResource::Script {
        url,
        kind,
        fetch_options,
        script_source,
    }
}

fn script_request(host: &HostState, resource: &PageResource) -> Result<FetchRequest, FetchError> {
    let PageResource::Script {
        url,
        fetch_options,
        script_source,
        ..
    } = resource
    else {
        unreachable!("only script resources are queued for fetching")
    };
    let mut request = FetchRequest::subresource(
        url,
        host.inherited_url.as_deref().unwrap_or(&host.document_url),
        RequestDestination::Script,
    )?;
    host.policy.check_request_with_script(
        RequestDestination::Script,
        url,
        0,
        Some(script_source),
    )?;
    request.policy = host.policy.clone();
    request.script_source = Some(script_source.clone());
    request.origin = Some(host.document_origin.clone());
    request.client = host.fetch_client;
    request.mode = fetch_options.mode;
    request.credentials = fetch_options.credentials;
    request.referrer_policy = fetch_options.referrer_policy;
    request.response_body_limit = MAX_SCRIPT_BYTES;
    Ok(request)
}

impl ChildRuntimes {
    /// The scripts that child documents ask for and that no fetch was started for yet.
    fn take_script_jobs(&mut self) -> Vec<Job> {
        let mut jobs = Vec::new();
        for (id, child) in &mut self.children {
            if let Some(document) = self.documents.get_mut(id) {
                for resource in document.queue.resources() {
                    if document.requested.insert(resource.clone()) {
                        jobs.push((*id, resource, ScriptOwner::Parser));
                    }
                }
            }
            for request in child.take_dynamic_script_requests() {
                jobs.push((
                    *id,
                    module_or_script(
                        request.source_url,
                        request.kind,
                        request.fetch_options,
                        request.script_source,
                    ),
                    ScriptOwner::Dynamic(request.node, request.integrity),
                ));
            }
            for (url, fetch_options) in child.take_module_requests() {
                jobs.push((
                    *id,
                    module_or_script(
                        url.clone(),
                        ScriptKind::Module,
                        fetch_options,
                        ScriptSource::default(),
                    ),
                    ScriptOwner::Module(url),
                ));
            }
        }
        jobs.retain(|(_, resource, _)| matches!(resource, PageResource::Script { .. }));
        jobs
    }

    fn script_integrity(&self, (document, resource, owner): &Job) -> Vec<String> {
        match owner {
            ScriptOwner::Parser => self
                .documents
                .get(document)
                .map(|frame| frame.queue.integrity(resource))
                .unwrap_or_default(),
            ScriptOwner::Dynamic(_, metadata) if !metadata.trim().is_empty() => {
                vec![metadata.clone()]
            }
            _ => Vec::new(),
        }
    }
}

impl ScriptRuntime {
    pub(super) fn start_frame_resources(&mut self) {
        let Some(frames) = &mut self.frames else {
            return;
        };
        for job in frames.take_script_jobs() {
            let frames = self.frames.as_mut().unwrap();
            let integrity = frames.script_integrity(&job);
            let (document, resource, owner) = job;
            let host = &frames.children[&document].host;
            match queue_fetch(host, document, |host| script_request(host, &resource)) {
                Ok(id) => {
                    frames
                        .fetches
                        .insert(id, FrameFetch::script(document, resource, owner, integrity));
                }
                Err(error) => self.finish_frame_script(document, resource, owner, Err(error)),
            }
        }
    }

    pub(super) fn finish_frame_script(
        &mut self,
        id: NodeId,
        resource: PageResource,
        owner: ScriptOwner,
        result: Result<(String, String), String>,
    ) {
        let Some(frames) = &mut self.frames else {
            return;
        };
        let Some(child) = frames.children.get_mut(&id) else {
            return;
        };
        match owner {
            ScriptOwner::Parser => {
                if let Err(error) = &result {
                    child.host.borrow_mut().diagnose(error.clone());
                }
                if let Some(document) = frames.documents.get_mut(&id) {
                    document.queue.complete(
                        &resource,
                        result.as_ref().ok().map(|(_, code)| code.as_str()),
                    );
                }
            }
            ScriptOwner::Dynamic(node, _) => {
                child.complete_dynamic_script(node, result.map(|(_, code)| code))
            }
            ScriptOwner::Module(url) => child.complete_module_fetch(url, result),
        }
    }
}
