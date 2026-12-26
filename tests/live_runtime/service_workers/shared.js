let visitors = 0;
onconnect = event => {
    const port = event.ports[0];
    port.onmessage = ({data, ports}) => {
        if (data.echo) port.postMessage({echo: data.echo});
        if (data.usePort) {
            ports[0].onmessage = () => ports[0].postMessage('pong');
            ports[0].postMessage('hello through the port');
        }
        if (data.makePort) {
            const channel = new MessageChannel();
            channel.port1.onmessage = () => channel.port1.postMessage('pong');
            port.postMessage('take this', [channel.port2]);
        }
    };
    port.postMessage({name, visitors: ++visitors, scope: self instanceof SharedWorkerGlobalScope &&
        typeof postMessage === 'undefined' ? 'SharedWorkerGlobalScope' : 'wrong'});
};
