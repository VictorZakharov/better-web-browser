use super::*;
use crate::engine::css::values::math::{Function, Rounding};

impl Budget {
    pub(super) fn extended_function<'i>(
        &mut self,
        input: &mut Parser<'i, '_>,
        name: &str,
        depth: usize,
    ) -> Result<'i, Value> {
        let function = if name == "round" {
            Function::Round(rounding_strategy(input))
        } else {
            Function::named(name).ok_or_else(|| input.new_custom_error(()))?
        };
        let mut values = input.parse_comma_separated(|p| self.sum(p, depth))?;
        let kind = common_kind(&values)
            .filter(|kind| accepts(function, *kind, values.len()))
            .ok_or_else(|| input.new_custom_error(()))?;
        if matches!(function, Function::Round(_)) && values.len() == 1 {
            values.push(Value::Number(self.node(input, Expression::Number(1.0))?));
        }
        let expression = self.node(
            input,
            Expression::Function(
                function,
                values.into_iter().map(Value::expression).collect(),
            ),
        )?;
        Ok(Value::typed(result_kind(function, kind), expression))
    }
}

/// The optional strategy and its comma at the start of `round()`.
fn rounding_strategy(input: &mut Parser<'_, '_>) -> Rounding {
    input
        .try_parse(|p| -> Result<'_, Rounding> {
            let name = p.expect_ident()?.to_ascii_lowercase();
            let strategy = match name.as_str() {
                "nearest" => Rounding::Nearest,
                "up" => Rounding::Up,
                "down" => Rounding::Down,
                "to-zero" => Rounding::ToZero,
                _ => return Err(p.new_custom_error(())),
            };
            p.expect_comma()?;
            Ok(strategy)
        })
        .unwrap_or(Rounding::Nearest)
}

/// Whether a function takes `count` arguments that all have the type `kind`.
fn accepts(function: Function, kind: Kind, count: usize) -> bool {
    match function {
        Function::Round(_) => count == 2 || kind == Kind::Number && count == 1,
        Function::Mod | Function::Rem | Function::Atan2 => count == 2,
        Function::Pow => kind == Kind::Number && count == 2,
        Function::Log => kind == Kind::Number && matches!(count, 1 | 2),
        Function::Hypot => true,
        Function::Abs | Function::Sign => count == 1,
        Function::Sin | Function::Cos | Function::Tan => {
            count == 1 && matches!(kind, Kind::Number | Kind::Angle)
        }
        Function::Sqrt | Function::Exp | Function::Asin | Function::Acos | Function::Atan => {
            count == 1 && kind == Kind::Number
        }
    }
}

fn result_kind(function: Function, kind: Kind) -> Kind {
    match function {
        Function::Sign | Function::Sin | Function::Cos | Function::Tan => Kind::Number,
        Function::Asin | Function::Acos | Function::Atan | Function::Atan2 => Kind::Angle,
        _ => kind,
    }
}
