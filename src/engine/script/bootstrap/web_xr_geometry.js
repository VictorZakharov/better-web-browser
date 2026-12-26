// Positions, directions and matrices of WebXR.
// https://immersive-web.github.io/webxr/#geometricprimitives
globalThis.__xr = (() => {
    'use strict';
    const slots = new WeakMap(), token = Symbol('XR');
    const fail = (message, name = 'InvalidStateError') => { throw new DOMException(message, name); };
    const guard = key => { if (key !== token) throw new TypeError('Illegal constructor'); };
    // Interfaces keep what they know outside their objects, where pages cannot change it.
    const slot = object => {
        const values = slots.get(object);
        if (!values) throw new TypeError('Illegal invocation');
        return values;
    };
    const readers = (Interface, names) => {
        for (const name of names)
            Object.defineProperty(Interface.prototype, name, {
                configurable: true, enumerable: true, get() { return slot(this)[name]; }
            });
    };
    const expose = (...interfaces) => {
        for (const Interface of interfaces) {
            for (const holder of [Interface.prototype, Interface])
                for (const name of Object.getOwnPropertyNames(holder)) {
                    const member = Object.getOwnPropertyDescriptor(holder, name);
                    if (['constructor', 'prototype', 'name', 'length'].includes(name) ||
                        member.enumerable) continue;
                    Object.defineProperty(holder, name, {...member, enumerable: true});
                }
            Object.defineProperty(Interface.prototype, Symbol.toStringTag,
                {value: Interface.name, configurable: true});
            Object.defineProperty(globalThis, Interface.name,
                {value: Interface, writable: true, configurable: true});
        }
    };

    // Transforms here are {position: [x, y, z], orientation: [x, y, z, w]}, with a unit quaternion.
    const IDENTITY = Object.freeze({position: [0, 0, 0], orientation: [0, 0, 0, 1]});
    const rotate = ([x, y, z, w], [a, b, c]) => {
        const tx = 2 * (y * c - z * b), ty = 2 * (z * a - x * c), tz = 2 * (x * b - y * a);
        return [a + w * tx + y * tz - z * ty, b + w * ty + z * tx - x * tz,
            c + w * tz + x * ty - y * tx];
    };
    // The transform that applies `second` first and `first` after it.
    const multiply = (first, second) => {
        const [ax, ay, az, aw] = first.orientation, [bx, by, bz, bw] = second.orientation;
        const moved = rotate(first.orientation, second.position);
        return {
            position: moved.map((value, axis) => value + first.position[axis]),
            orientation: [aw * bx + ax * bw + ay * bz - az * by, aw * by - ax * bz + ay * bw + az * bx,
                aw * bz + ax * by - ay * bx + az * bw, aw * bw - ax * bx - ay * by - az * bz]
        };
    };
    const invert = ({position, orientation: [x, y, z, w]}) => {
        const orientation = [-x, -y, -z, w];
        return {position: rotate(orientation, position).map(value => 0 - value), orientation};
    };
    const matrix = ({position: [px, py, pz], orientation: [x, y, z, w]}) => new Float32Array([
        1 - 2 * (y * y + z * z), 2 * (x * y + z * w), 2 * (x * z - y * w), 0,
        2 * (x * y - z * w), 1 - 2 * (x * x + z * z), 2 * (y * z + x * w), 0,
        2 * (x * z + y * w), 2 * (y * z - x * w), 1 - 2 * (x * x + y * y), 0,
        px, py, pz, 1
    ]);
    // What a camera with this field of view sees, in the clip space of WebGL.
    const perspective = (fieldOfView, aspect, near, far) => {
        const scale = 1 / Math.tan(fieldOfView / 2);
        const depth = far === Infinity ? -1 : (far + near) / (near - far);
        const offset = far === Infinity ? -2 * near : 2 * far * near / (near - far);
        return new Float32Array([scale / aspect, 0, 0, 0, 0, scale, 0, 0, 0, 0, depth, -1, 0, 0, offset, 0]);
    };

    const point = (init, name, w) => {
        if (init === undefined || init === null) init = {};
        else if (typeof init !== 'object' && typeof init !== 'function')
            throw new TypeError(`${name} must be a dictionary`);
        return ['x', 'y', 'z', 'w'].map(axis => {
            const value = init[axis] === undefined ? (axis === 'w' ? w : 0) : Number(init[axis]);
            if (!Number.isFinite(value)) throw new TypeError(`${name}.${axis} must be finite`);
            return value;
        });
    };
    class XRRigidTransform {
        constructor(position, orientation) {
            position = point(position, 'position', 1);
            orientation = point(orientation, 'orientation', 1);
            if (position[3] !== 1) throw new TypeError('position.w must be 1');
            const length = Math.hypot(...orientation);
            if (length === 0) fail('The orientation must not be zero.');
            slots.set(this, {transform: {
                position: position.slice(0, 3), orientation: orientation.map(value => value / length)}});
        }
        get position() {
            const state = slot(this), [x, y, z] = state.transform.position;
            return state.position ??= new DOMPointReadOnly(x, y, z, 1);
        }
        get orientation() {
            const state = slot(this);
            return state.orientation ??= new DOMPointReadOnly(...state.transform.orientation);
        }
        get matrix() {
            const state = slot(this);
            return state.matrix ??= matrix(state.transform);
        }
        get inverse() {
            const state = slot(this);
            if (!state.inverse) {
                state.inverse = rigid(invert(state.transform));
                slot(state.inverse).inverse = this;
            }
            return state.inverse;
        }
    }
    const rigid = transform => {
        const result = new XRRigidTransform();
        slot(result).transform = transform;
        return result;
    };
    expose(XRRigidTransform);
    return {IDENTITY, expose, fail, guard, invert, multiply, perspective, readers, rigid, slot, slots, token};
})();
