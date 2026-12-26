// Shared by the fixture pages: records failed checks, then ends the run.
const failures = [];
const check = (name, actual, ...rest) => {
    const expected = rest.length ? rest[0] : true;
    if (JSON.stringify(actual) !== JSON.stringify(expected))
        failures.push(name + ': ' + JSON.stringify(actual) + ' instead of ' + JSON.stringify(expected));
};
const once = (target, type) => new Promise(resolve => target.addEventListener(type, resolve, {once: true}));
const within = (promise, name) => Promise.race([promise, new Promise((_, reject) =>
    setTimeout(() => reject(Error(name + ' took too long')), 8000))]);
const finish = name => {
    document.title = failures.length ? 'failed: ' + failures.join('; ') : name + ' passed';
    console.info('__WORKERS_DONE__');
};
const run = (name, steps) => steps().catch(error => failures.push(String(error?.stack ?? error)))
    .then(() => finish(name));
