//! One evaluation of a root module with everything that it imports.
use super::*;

pub(super) struct Graph<'a, 's> {
    pub(super) context: v8::Local<'s, v8::Context>,
    pub(super) registry: Rc<ModuleRegistry>,
    pub(super) imports: Rc<super::super::dynamic_imports::Imports>,
    pub(super) root_url: &'a str,
    pub(super) root_source: &'a str,
    pub(super) loaded_sources: &'a HashMap<String, String>,
}

impl Graph<'_, '_> {
    /// Compiles the modules that are loaded and returns the URLs of the missing ones.
    pub(super) fn prepare(
        &self,
        tc: &mut v8::PinnedRef<'_, v8::TryCatch<v8::HandleScope>>,
    ) -> JsResult<Vec<String>> {
        let root_url = self.root_url;
        let mut queue = VecDeque::from([root_url.to_string()]);
        let mut queued = HashSet::from([root_url.to_string()]);
        let mut missing = Vec::new();

        while let Some(url) = queue.pop_front() {
            self.inherit_origin(&url);
            let module = self.module(tc, &url)?;
            // A module that already threw keeps its error, which evaluating the root rethrows.
            // Its imports are loaded, and V8 no longer gives its script ID.
            if module.get_status() == v8::ModuleStatus::Errored {
                continue;
            }
            let script_id = module
                .script_id()
                .ok_or_else(|| type_error("compiled source-text module has no script ID"))?;
            self.registry
                .url_by_script_id
                .borrow_mut()
                .insert(script_id, url.clone());
            self.registry
                .by_url
                .borrow_mut()
                .insert(url.clone(), v8::Global::new(tc, module));
            for dependency in self.dependencies(tc, &url, module)? {
                if self.is_missing(&dependency) {
                    if !missing.contains(&dependency) {
                        missing.push(dependency);
                    }
                } else if queued.insert(dependency.clone()) {
                    queue.push_back(dependency);
                }
            }
        }
        Ok(missing)
    }

    fn is_missing(&self, url: &str) -> bool {
        url != self.root_url
            && !self.loaded_sources.contains_key(url)
            && !self.registry.by_url.borrow().contains_key(url)
    }

    /// Gives a dependency the fetch settings of the root, with its own base URL.
    fn inherit_origin(&self, url: &str) {
        let inherited = self.imports.origins.borrow().get(self.root_url).cloned();
        if let Some(mut origin) = inherited {
            if url != self.root_url {
                origin.base = url.to_string();
            }
            self.imports
                .origins
                .borrow_mut()
                .entry(url.to_string())
                .or_insert(origin);
        }
    }

    /// The compiled module. An error stays with the root, so that it never runs later.
    fn module<'t>(
        &self,
        tc: &mut v8::PinnedRef<'t, v8::TryCatch<v8::HandleScope>>,
        url: &str,
    ) -> JsResult<v8::Local<'t, v8::Module>> {
        let cached_error = self.registry.errors.borrow().get(url).cloned();
        if let Some(error) = cached_error {
            let error = v8::Local::new(tc, error);
            self.registry
                .errors
                .borrow_mut()
                .insert(self.root_url.into(), v8::Global::new(tc, error));
            return Err(type_error(error.to_rust_string_lossy(tc)));
        }
        let cached = self.registry.by_url.borrow().get(url).cloned();
        if let Some(cached) = cached {
            return Ok(v8::Local::new(tc, cached));
        }
        let source = if url == self.root_url {
            self.root_source
        } else {
            self.loaded_sources
                .get(url)
                .expect("queued module source is present")
        };
        let compiled = compile_module(tc, url, source);
        if compiled.is_err()
            && let Some(exception) = tc.exception()
        {
            let mut errors = self.registry.errors.borrow_mut();
            errors.insert(self.root_url.into(), v8::Global::new(tc, exception));
            errors.insert(url.into(), v8::Global::new(tc, exception));
        }
        compiled
    }

    /// The resolved URLs of a module's static imports.
    fn dependencies(
        &self,
        tc: &mut v8::PinnedRef<'_, v8::TryCatch<v8::HandleScope>>,
        url: &str,
        module: v8::Local<v8::Module>,
    ) -> JsResult<Vec<String>> {
        let requests = module.get_module_requests();
        let mut dependencies = Vec::with_capacity(requests.length());
        for index in 0..requests.length() {
            let request = requests
                .get(tc, index)
                .and_then(|request| v8::Local::<v8::ModuleRequest>::try_from(request).ok())
                .ok_or_else(|| type_error("V8 returned an invalid module request"))?;
            if request.get_phase() != v8::ModuleImportPhase::kEvaluation {
                return Err(type_error("source-phase module imports are not supported"));
            }
            let specifier = request.get_specifier().to_rust_string_lossy(tc);
            if request.get_import_attributes().length() != 0 {
                return Err(type_error("import attributes are not supported"));
            }
            let base = self
                .imports
                .origins
                .borrow()
                .get(url)
                .map_or_else(|| url.to_string(), |origin| origin.base.clone());
            dependencies
                .push(resolve_in_context(self.context, &base, &specifier).map_err(type_error)?);
        }
        Ok(dependencies)
    }

    pub(super) fn run(
        &self,
        tc: &mut v8::PinnedRef<'_, v8::TryCatch<v8::HandleScope>>,
    ) -> JsResult<EngineModuleEvaluation> {
        let root = self
            .registry
            .by_url
            .borrow()
            .get(self.root_url)
            .cloned()
            .ok_or_else(|| type_error("root module was not compiled"))?;
        let root = v8::Local::new(tc, root);
        if root.get_status() == v8::ModuleStatus::Uninstantiated {
            root.instantiate_module(tc, resolve_module)
                .filter(|instantiated| *instantiated)
                .ok_or_else(|| caught_error(tc, "instantiate module graph"))?;
        }
        let promise = root
            .evaluate(tc)
            .and_then(|value| v8::Local::<v8::Promise>::try_from(value).ok())
            .ok_or_else(|| caught_error(tc, "evaluate module graph"))?;
        tc.perform_microtask_checkpoint();
        Ok(match promise.state() {
            v8::PromiseState::Fulfilled => EngineModuleEvaluation::Fulfilled,
            v8::PromiseState::Rejected => EngineModuleEvaluation::Rejected(
                promise
                    .result(tc)
                    .to_string(tc)
                    .map(|value| value.to_rust_string_lossy(tc))
                    .unwrap_or_else(|| "module evaluation rejected".into()),
            ),
            v8::PromiseState::Pending => {
                EngineModuleEvaluation::Pending(v8::Global::new(tc, promise))
            }
        })
    }
}
