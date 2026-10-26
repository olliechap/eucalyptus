//! Tool contracts (MCP-09): every tool ships example calls, and every example passes the tool's
//! input schema.
//!
//! [`check_contract`] is what the generated contract tests run on each tool of a catalogue. A
//! tool whose arguments are all optional may leave its examples out: the empty call stands in
//! for them ([`contract_examples`]). A tool with a required argument needs at least one example,
//! so a schema change that breaks how the tool is called shows up as a failing example.

use std::fmt;

use serde_json::{json, Value};

use crate::{validate, ToolDesc, ToolExample};

/// Why a tool fails its contract.
#[derive(Clone, Debug, PartialEq)]
pub enum ContractProblem {
    /// The tool has a required argument and no example.
    NoExample { tool: &'static str },
    /// An example does not pass the input schema.
    Invalid {
        tool: &'static str,
        example: &'static str,
        error: String,
    },
}

impl fmt::Display for ContractProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ContractProblem::NoExample { tool } => {
                write!(f, "{tool} has required arguments and no example")
            }
            ContractProblem::Invalid {
                tool,
                example,
                error,
            } => write!(f, "{tool} example \"{example}\" fails its schema: {error}"),
        }
    }
}

/// The calls a tool's contract tests make: its examples, or the empty call for a tool that has
/// none and needs no argument.
pub fn contract_examples(tool: &ToolDesc) -> Vec<ToolExample> {
    if !tool.examples.is_empty() || requires_arguments(tool) {
        return tool.examples.clone();
    }
    vec![ToolExample {
        title: "No arguments",
        args: json!({}),
    }]
}

/// Checks `tool`'s examples against its input schema. Empty means it keeps its contract.
pub fn check_contract(tool: &ToolDesc) -> Vec<ContractProblem> {
    let examples = contract_examples(tool);
    if examples.is_empty() {
        return vec![ContractProblem::NoExample { tool: tool.name }];
    }
    examples
        .iter()
        .filter_map(|example| {
            validate(&tool.input, &example.args)
                .err()
                .map(|error| ContractProblem::Invalid {
                    tool: tool.name,
                    example: example.title,
                    error: error.to_string(),
                })
        })
        .collect()
}

fn requires_arguments(tool: &ToolDesc) -> bool {
    tool.input
        .get("required")
        .and_then(Value::as_array)
        .is_some_and(|required| !required.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Permission;

    fn spawn() -> ToolDesc {
        ToolDesc::new("demo_spawn", "Spawn", "Spawns.", Permission::WorldWrite).input(json!({
            "type": "object",
            "properties": {
                "session": { "type": "string" },
                "count": { "type": "integer", "minimum": 1 },
            },
            "required": ["session"],
            "additionalProperties": false,
        }))
    }

    #[test]
    fn a_tool_with_valid_examples_keeps_its_contract() {
        let tool = spawn()
            .example("One", json!({ "session": "s1" }))
            .example_json("Three", r#"{"session":"s1","count":3}"#);
        assert_eq!(check_contract(&tool), []);
        assert_eq!(contract_examples(&tool).len(), 2);
    }

    #[test]
    fn a_tool_whose_example_no_longer_validates_fails() {
        // The schema renamed `count` to `n`; the old example now fails.
        let mut tool = spawn().example("Three", json!({ "session": "s1", "count": 3 }));
        tool.input["properties"]["n"] = tool.input["properties"]["count"].take();
        tool.input["properties"]
            .as_object_mut()
            .unwrap()
            .remove("count");
        let problems = check_contract(&tool);
        assert_eq!(problems.len(), 1);
        assert!(
            problems[0]
                .to_string()
                .starts_with("demo_spawn example \"Three\" fails"),
            "{}",
            problems[0]
        );
        let wrong_type = spawn().example("Bad", json!({ "session": 1 }));
        assert_eq!(check_contract(&wrong_type).len(), 1);
    }

    #[test]
    fn a_required_argument_needs_an_example() {
        assert_eq!(
            check_contract(&spawn()),
            [ContractProblem::NoExample { tool: "demo_spawn" }]
        );
    }

    #[test]
    fn a_tool_without_arguments_is_called_empty() {
        let tool = ToolDesc::new("demo_list", "List", "Lists.", Permission::CatalogueRead);
        assert_eq!(check_contract(&tool), []);
        assert_eq!(contract_examples(&tool)[0].args, json!({}));
    }

    #[test]
    #[should_panic(expected = "demo_spawn: example")]
    fn an_example_that_is_not_json_names_its_tool() {
        let _ = spawn().example_json("Broken", "{session:");
    }
}
