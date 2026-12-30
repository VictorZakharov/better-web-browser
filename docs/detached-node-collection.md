# Collecting detached nodes

A page may have up to 100,000 DOM nodes (`MAX_DOM_NODES`). Nodes that left the document count too, for as long as script could still reach them. This note says how Breeze finds out that it cannot.

## Why it is needed

Script knows a node by its wrapper, a JavaScript object. `HostState` maps numbers to nodes, and the bootstrap's `cache` maps the same numbers to wrappers. Both maps hold what they contain, so without a way out every node that a page ever made would stay. A page that rebuilds a small panel with `innerHTML` several times a second reached the limit within minutes, and the next change to the panel failed.

## What must stay true

Script that holds any node of a detached tree can walk to all the others, and must find the same wrappers there, with their listeners and own properties. So a detached tree is kept or dropped as a whole. Shadow trees and template contents belong to the tree of their element.

## How it works

`HostState::sweep_detached_trees` runs after a task once the registry holds 20,000 nodes, and again each time it has grown by 10,000. Small pages never pay for it. For each tree that is not in a document:

1. **No live wrapper:** the tree is dropped from the registry. The wrapper table is weak, so V8 has already found that nothing reaches the tree.
2. **Live wrappers:** the bootstrap takes them out of `cache` and links them to one another through a `WeakMap`. If script holds one, all of them live. If it holds none, V8 can collect them, and a later sweep finds the first case.

V8 is asked to start marking when a sweep releases 5,000 nodes or more. From 75,000 nodes on, the page waits for a full collection instead of running into the limit.

The links describe the tree at the moment of the release. So before script changes a released tree, or gets a wrapper in it that is not cached, `retainDetachedTree` puts the whole tree back into `cache`. The next sweep starts again.

## What is not collected

- Trees with an element that can act without script holding it, such as an image that is still loading or a playing `audio` element. `ACTIVE_TAGS` lists them.
- Whole documents, such as those from `DOMParser`.
- Anything during a single task. A loop that makes 100,000 nodes without returning to the event loop still reaches the limit.
