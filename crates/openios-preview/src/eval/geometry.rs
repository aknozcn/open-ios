//! `GeometryReader` and custom `Layout` types (P6d).
//!
//! The interpreter has no layout engine of its own, so a reader's closure is
//! evaluated for the proxy the engine reported in the previous round (zero in
//! the first); `lib.rs` runs the rounds. Inside the closure the proxy's
//! `size`, `safeAreaInsets` and `frame(in:)` members are numbers, and simple
//! arithmetic (`+ - * /`, parentheses, `min`, `max`, `CGFloat(...)`) over them
//! is accepted wherever a number is. A `Layout` declared in the file cannot be
//! run without Swift: it is a visible placeholder with a diagnostic.

use std::collections::HashMap;

use tree_sitter::Node as Syntax;

use super::{named_children, Evaluator};
use openios_engine::geometry::Proxy;
use openios_engine::scene::nested::{Node, NodeKind};
use openios_engine::scene::Span;

/// The proxy each reader's closure is evaluated for, by the source position
/// of the `GeometryReader` call.
pub(crate) type Proxies = HashMap<(u32, u32), Proxy>;

impl<'a> Evaluator<'a> {
    /// `GeometryReader { proxy in ... }`; `None` for any other form.
    pub(super) fn geometry_reader(&mut self, span: Span, suffix: Syntax) -> Option<Node> {
        let arguments = self.arguments(suffix)?;
        if !arguments.values.is_empty() {
            return None;
        }
        let lambda = arguments.closure?;
        let name = self.closure_parameter(lambda)?;
        let proxy = self
            .proxies
            .get(&(span.line, span.col))
            .copied()
            .unwrap_or(Proxy::ZERO);
        self.scope.push((name, proxy));
        let children = self.closure_with_parameter(lambda);
        self.scope.pop();
        Some(Node {
            kind: NodeKind::GeometryReader {
                children: children?,
            },
            span,
        })
    }

    /// The name of the one parameter of a closure (`_` for an ignored one).
    fn closure_parameter(&self, lambda: Syntax) -> Option<&'a str> {
        let signature = named_children(lambda)
            .into_iter()
            .find(|part| part.kind() == "lambda_function_type")?;
        let parameters = named_children(signature)
            .into_iter()
            .find(|part| part.kind() == "lambda_function_type_parameters")?;
        let [only] = named_children(parameters)[..] else {
            return None;
        };
        Some(self.text(only.child_by_field_name("name")?))
    }

    /// The views of a closure that takes one parameter.
    fn closure_with_parameter(&mut self, lambda: Syntax) -> Option<Vec<Node>> {
        let mut views = Vec::new();
        for part in named_children(lambda) {
            match part.kind() {
                "lambda_function_type" => {}
                "statements" => {
                    for statement in named_children(part) {
                        views.extend(self.statement(statement));
                    }
                }
                _ => return None,
            }
        }
        Some(views)
    }

    /// A struct of the file that conforms to `Layout`.
    pub(super) fn is_layout_type(&self, name: &str) -> bool {
        self.layout_types.contains(&name)
    }

    /// The value of a proxy member or an arithmetic expression over them;
    /// only inside a `GeometryReader` closure.
    pub(super) fn proxy_number(&self, node: Syntax) -> Option<f32> {
        if self.scope.is_empty() {
            return None;
        }
        match node.kind() {
            "navigation_expression" | "simple_identifier" => self.proxy_member(node),
            "tuple_expression" | "parenthesized_expression" => {
                let [inner] = named_children(node)[..] else {
                    return None;
                };
                self.number(inner)
            }
            "additive_expression" | "multiplicative_expression" => {
                let lhs = self.number(node.child_by_field_name("lhs")?)?;
                let rhs = self.number(node.child_by_field_name("rhs")?)?;
                let between = self.source.get(
                    node.child_by_field_name("lhs")?.end_byte()
                        ..node.child_by_field_name("rhs")?.start_byte(),
                )?;
                let value = match between.trim() {
                    "+" => lhs + rhs,
                    "-" => lhs - rhs,
                    "*" => lhs * rhs,
                    "/" if rhs != 0.0 => lhs / rhs,
                    _ => return None,
                };
                value.is_finite().then_some(value)
            }
            "call_expression" => {
                let [callee, suffix] = named_children(node)[..] else {
                    return None;
                };
                let arguments = self.arguments(suffix)?;
                let numbers: Option<Vec<f32>> = arguments
                    .values
                    .iter()
                    .map(|&(label, value)| label.is_none().then(|| self.number(value))?)
                    .collect();
                match (self.text(callee), &numbers?[..]) {
                    ("CGFloat" | "Double" | "Float", &[x]) => Some(x),
                    ("min", &[a, b]) => Some(a.min(b)),
                    ("max", &[a, b]) => Some(a.max(b)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// `proxy.size.width`, `proxy.safeAreaInsets.top`,
    /// `proxy.frame(in: .global).midX` and so on.
    fn proxy_member(&self, node: Syntax) -> Option<f32> {
        let compact: String = self
            .text(node)
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let (name, rest) = compact.split_once('.')?;
        let proxy = self.scope.iter().rev().find(|(n, _)| *n == name)?.1;
        let (w, h) = proxy.size;
        let (x, y) = proxy.origin;
        let safe = proxy.safe;
        match rest {
            "size.width" => return Some(w),
            "size.height" => return Some(h),
            "safeAreaInsets.top" => return Some(safe.top),
            "safeAreaInsets.leading" => return Some(safe.leading),
            "safeAreaInsets.bottom" => return Some(safe.bottom),
            "safeAreaInsets.trailing" => return Some(safe.trailing),
            _ => {}
        }
        // `frame(in: .local)` is at the origin, `.global` at the reader's frame.
        let inner = rest.strip_prefix("frame(in:")?;
        let (space, member) = inner.split_once(").")?;
        let (ox, oy) = match space.rsplit('.').next()? {
            "local" => (0.0, 0.0),
            "global" => (x, y),
            _ => return None,
        };
        Some(match member {
            "minX" => ox,
            "midX" => ox + w / 2.0,
            "maxX" => ox + w,
            "minY" => oy,
            "midY" => oy + h / 2.0,
            "maxY" => oy + h,
            "width" => w,
            "height" => h,
            _ => return None,
        })
    }
}
