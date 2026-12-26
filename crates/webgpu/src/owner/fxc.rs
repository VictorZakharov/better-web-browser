//! Shader rewrites for constructs that Naga translates but FXC rejects.
//!
//! Direct3D's system compiler refuses to store through a dynamically indexed
//! component or column of some local variables (X3500), and refuses to declare a struct
//! holding an array of more than 65536 elements (X3059), even one that only
//! describes a storage buffer. Both are ordinary WGSL. Shaders without them
//! keep their original source, and with it exact diagnostics.
use wgpu_core::naga::valid::{Capabilities, ValidationFlags, Validator};
use wgpu_core::naga::{
    AddressSpace, Arena, ArraySize, BinaryOperator, Block, Expression, Function, GlobalVariable,
    Handle, Literal, LocalVariable, Module, Range, Scalar, Span, Statement, Type, TypeInner,
    UniqueArena, VectorSize, front::wgsl,
};

const MAX_ARRAY_ELEMENTS: u32 = 65_536;

/// The rewritten module, or `None` when `code` should be compiled as it is.
pub(super) fn rewrite(code: &str) -> Option<Module> {
    let mut module = wgsl::parse_str(code).ok()?;
    let original = module.clone();
    let mut changed = unbound_large_arrays(&mut module);
    let Module {
        types,
        global_variables,
        functions,
        entry_points,
        ..
    } = &mut module;
    let functions = functions
        .iter_mut()
        .map(|(_, function)| function)
        .chain(entry_points.iter_mut().map(|entry| &mut entry.function));
    for function in functions {
        let mut body = std::mem::take(&mut function.body);
        changed |= Stores {
            types,
            globals: global_variables,
            function,
        }
        .block(&mut body);
        function.body = body;
    }
    // Errors must describe the author's module, so an invalid one is left to
    // the ordinary path, as is any module this pass cannot express correctly.
    (changed && valid(&original) && valid(&module)).then_some(module)
}

fn valid(module: &Module) -> bool {
    Validator::new(ValidationFlags::all(), Capabilities::all())
        .validate(module)
        .is_ok()
}

/// Declare the large final array of a storage buffer struct without a length.
/// The struct keeps its size, so binding validation is unchanged, and bounds
/// checks then use the bound range instead of the declared length.
fn unbound_large_arrays(module: &mut Module) -> bool {
    let mut arrays = Vec::new();
    for (_, variable) in module.global_variables.iter() {
        if !matches!(variable.space, AddressSpace::Storage { .. }) {
            continue;
        }
        let TypeInner::Struct { members, .. } = &module.types[variable.ty].inner else {
            continue;
        };
        let Some(last) = members.last() else { continue };
        if let TypeInner::Array {
            size: ArraySize::Constant(length),
            ..
        } = module.types[last.ty].inner
            && length.get() > MAX_ARRAY_ELEMENTS
        {
            arrays.push(last.ty);
        }
    }
    for &array in &arrays {
        let mut ty = module.types[array].clone();
        if let TypeInner::Array { size, .. } = &mut ty.inner {
            *size = ArraySize::Dynamic;
        }
        if module.types.get(&ty).is_none() {
            module.types.replace(array, ty);
        }
    }
    !arrays.is_empty()
}

struct Stores<'a> {
    types: &'a mut UniqueArena<Type>,
    globals: &'a Arena<GlobalVariable>,
    function: &'a mut Function,
}

/// What a pointer into function or private memory refers to.
enum Place {
    Type(Handle<Type>),
    Column(VectorSize),
}

impl Stores<'_> {
    fn block(&mut self, block: &mut Block) -> bool {
        let mut changed = false;
        let mut index = 0;
        while index < block.len() {
            let replacement = match &mut block[index] {
                Statement::Block(inner) => {
                    changed |= self.block(inner);
                    None
                }
                Statement::If { accept, reject, .. } => {
                    changed |= self.block(accept);
                    changed |= self.block(reject);
                    None
                }
                Statement::Switch { cases, .. } => {
                    for case in cases {
                        changed |= self.block(&mut case.body);
                    }
                    None
                }
                Statement::Loop {
                    body, continuing, ..
                } => {
                    changed |= self.block(body);
                    changed |= self.block(continuing);
                    None
                }
                Statement::Store { pointer, value } => {
                    let (pointer, value) = (*pointer, *value);
                    self.indexed_store(pointer, value)
                }
                _ => None,
            };
            if let Some(replacement) = replacement {
                // Visited again: a stored component's vector may itself be a
                // dynamically indexed matrix column.
                block.splice(index..=index, replacement);
                changed = true;
            } else {
                index += 1;
            }
        }
        changed
    }

    fn indexed_store(
        &mut self,
        pointer: Handle<Expression>,
        value: Handle<Expression>,
    ) -> Option<Block> {
        if let Some(array) = self.struct_array(pointer) {
            return self.localized_store(array, pointer, value);
        }
        let Expression::Access { base, index } = self.function.expressions[pointer] else {
            return None;
        };
        match self.place(base)? {
            Place::Column(size) => Some(self.component_store(base, size, index, value)),
            Place::Type(ty) => match self.types[ty].inner {
                TypeInner::Vector { size, .. } => {
                    Some(self.component_store(base, size, index, value))
                }
                TypeInner::Matrix { columns, .. } => {
                    Some(self.column_store(base, columns, index, value))
                }
                _ => None,
            },
        }
    }

    /// The outermost dynamically indexed array that is a member of a struct.
    fn struct_array(&self, pointer: Handle<Expression>) -> Option<Handle<Expression>> {
        let (base, dynamic) = match self.function.expressions[pointer] {
            Expression::Access { base, .. } => (base, true),
            Expression::AccessIndex { base, .. } => (base, false),
            _ => return None,
        };
        let outer = self.struct_array(base);
        if outer.is_some() || !dynamic || !self.within_struct(base) {
            return outer;
        }
        match self.place(base)? {
            Place::Type(ty) => {
                matches!(self.types[ty].inner, TypeInner::Array { .. }).then_some(base)
            }
            Place::Column(_) => None,
        }
    }

    fn within_struct(&self, pointer: Handle<Expression>) -> bool {
        let (Expression::Access { base, .. } | Expression::AccessIndex { base, .. }) =
            self.function.expressions[pointer]
        else {
            return false;
        };
        let holder = match self.place(base) {
            Some(Place::Type(ty)) => matches!(self.types[ty].inner, TypeInner::Struct { .. }),
            _ => false,
        };
        holder || self.within_struct(base)
    }

    /// `s.a[i] = x` becomes `var t = s.a; t[i] = x; s.a = t`.
    fn localized_store(
        &mut self,
        array: Handle<Expression>,
        pointer: Handle<Expression>,
        value: Handle<Expression>,
    ) -> Option<Block> {
        let Place::Type(ty) = self.place(array)? else {
            return None;
        };
        let mut path = Vec::new();
        let mut step = pointer;
        while step != array {
            let expression = self.function.expressions[step].clone();
            step = match expression {
                Expression::Access { base, .. } | Expression::AccessIndex { base, .. } => base,
                _ => return None,
            };
            path.push(expression);
        }
        let copy = self.function.local_variables.append(
            LocalVariable {
                name: None,
                ty,
                init: None,
            },
            Span::UNDEFINED,
        );
        let copy = self.append(Expression::LocalVariable(copy));
        let load = self.append(Expression::Load { pointer: array });
        let mut target = copy;
        for mut expression in path.into_iter().rev() {
            if let Expression::Access { base, .. } | Expression::AccessIndex { base, .. } =
                &mut expression
            {
                *base = target;
            }
            target = self.append(expression);
        }
        let changed = self.append(Expression::Load { pointer: copy });
        Some(Block::from_vec(vec![
            Statement::Emit(Range::new_from_bounds(load, target)),
            Statement::Store {
                pointer: copy,
                value: load,
            },
            Statement::Store {
                pointer: target,
                value,
            },
            Statement::Emit(Range::new_from_bounds(changed, changed)),
            Statement::Store {
                pointer: array,
                value: changed,
            },
        ]))
    }

    /// `m[i] = v` becomes `m[k] = select(m[k], v, i == k)` for every column.
    fn column_store(
        &mut self,
        matrix: Handle<Expression>,
        columns: VectorSize,
        index: Handle<Expression>,
        value: Handle<Expression>,
    ) -> Block {
        let numbers: Vec<_> = (0..columns as u32)
            .map(|column| self.append(Expression::Literal(Literal::U32(column))))
            .collect();
        let index = self.unsigned(index);
        let mut stores = Vec::new();
        let mut last = index;
        for (column, number) in numbers.into_iter().enumerate() {
            let condition = self.append(Expression::Binary {
                op: BinaryOperator::Equal,
                left: index,
                right: number,
            });
            let pointer = self.append(Expression::AccessIndex {
                base: matrix,
                index: column as u32,
            });
            let reject = self.append(Expression::Load { pointer });
            last = self.append(Expression::Select {
                condition,
                accept: value,
                reject,
            });
            stores.push(Statement::Store {
                pointer,
                value: last,
            });
        }
        stores.insert(0, Statement::Emit(Range::new_from_bounds(index, last)));
        Block::from_vec(stores)
    }

    /// WGSL indices are `i32` or `u32`; a negative one matches no element.
    fn unsigned(&mut self, index: Handle<Expression>) -> Handle<Expression> {
        self.append(Expression::As {
            expr: index,
            target: Scalar::U32,
        })
    }

    /// `v[i] = x` becomes `v = select(v, vec(x), vec(i) == vec(0, 1, …))`.
    fn component_store(
        &mut self,
        base: Handle<Expression>,
        size: VectorSize,
        index: Handle<Expression>,
        value: Handle<Expression>,
    ) -> Block {
        let indices = self.types.insert(
            Type {
                name: None,
                inner: TypeInner::Vector {
                    size,
                    scalar: Scalar::U32,
                },
            },
            Span::UNDEFINED,
        );
        let literals = (0..size as u32)
            .map(|lane| self.append(Expression::Literal(Literal::U32(lane))))
            .collect();
        let selected = self.unsigned(index);
        let first = selected;
        let selected = self.append(Expression::Splat {
            size,
            value: selected,
        });
        let lanes = self.append(Expression::Compose {
            ty: indices,
            components: literals,
        });
        let condition = self.append(Expression::Binary {
            op: BinaryOperator::Equal,
            left: selected,
            right: lanes,
        });
        let reject = self.append(Expression::Load { pointer: base });
        let accept = self.append(Expression::Splat { size, value });
        let result = self.append(Expression::Select {
            condition,
            accept,
            reject,
        });
        Block::from_vec(vec![
            Statement::Emit(Range::new_from_bounds(first, result)),
            Statement::Store {
                pointer: base,
                value: result,
            },
        ])
    }

    fn append(&mut self, expression: Expression) -> Handle<Expression> {
        self.function
            .expressions
            .append(expression, Span::UNDEFINED)
    }

    fn argument_place(&self, index: u32) -> Option<Place> {
        let ty = self.function.arguments[index as usize].ty;
        match self.types[ty].inner {
            TypeInner::Pointer {
                base,
                space: AddressSpace::Function | AddressSpace::Private,
            } => Some(Place::Type(base)),
            _ => None,
        }
    }

    fn place(&self, pointer: Handle<Expression>) -> Option<Place> {
        let (base, member) = match self.function.expressions[pointer] {
            Expression::LocalVariable(variable) => {
                return Some(Place::Type(self.function.local_variables[variable].ty));
            }
            Expression::GlobalVariable(variable) => {
                let variable = &self.globals[variable];
                return (variable.space == AddressSpace::Private)
                    .then_some(Place::Type(variable.ty));
            }
            Expression::FunctionArgument(index) => return self.argument_place(index),
            Expression::Access { base, .. } => (base, None),
            Expression::AccessIndex { base, index } => (base, Some(index)),
            _ => return None,
        };
        let Place::Type(ty) = self.place(base)? else {
            return None;
        };
        self.member_place(ty, member)
    }

    /// What indexing a value of type `ty` selects; only structures need the index.
    fn member_place(&self, ty: Handle<Type>, member: Option<u32>) -> Option<Place> {
        match &self.types[ty].inner {
            TypeInner::Array { base, .. } => Some(Place::Type(*base)),
            TypeInner::Matrix { rows, .. } => Some(Place::Column(*rows)),
            TypeInner::Struct { members, .. } => {
                Some(Place::Type(members.get(member? as usize)?.ty))
            }
            _ => None,
        }
    }
}
