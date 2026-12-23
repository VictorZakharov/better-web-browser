//! Pictures that are decoded while the script runs on, see `canvas_bitmap.js`.
use super::*;
use crate::engine::script::canvas_host::decode_task::Decodes;
use std::cell::RefCell;
use std::rc::Rc;

pub(super) fn dispatch(
    scope: &mut v8::PinScope,
    operation: &str,
    arguments: v8::FunctionCallbackArguments,
    mut output: v8::ReturnValue,
) {
    let decodes = match scope.get_slot::<Rc<RefCell<Decodes>>>() {
        Some(decodes) => decodes.clone(),
        None => {
            let decodes = Rc::<RefCell<Decodes>>::default();
            scope.set_slot(decodes.clone());
            decodes
        }
    };
    let result = if operation == "canvasDecodeStart" {
        let mut values = Vec::with_capacity(5);
        for index in 0..arguments.length().min(5) {
            match values::value_from_v8(scope, arguments.get(index)) {
                Ok(value) => values.push(value),
                Err(error) => return throw_error(scope, error),
            }
        }
        // Zero makes the script decode in place, which is quicker for most small pictures.
        let slow = values
            .get(1)
            .and_then(JsValue::as_bytes)
            .is_some_and(crate::engine::image_decodes_slowly);
        let number = if slow {
            decodes.borrow_mut().start(&values)
        } else {
            0
        };
        JsValue::from(f64::from(number))
    } else {
        let number = arguments.get(1).uint32_value(scope).unwrap_or(0);
        decodes.borrow_mut().take(number)
    };
    match values::value_to_v8_owned(scope, result) {
        Ok(result) => output.set(result),
        Err(error) => throw_error(scope, error),
    }
}
