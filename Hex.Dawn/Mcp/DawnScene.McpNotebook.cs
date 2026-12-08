using System.Text.Json.Nodes;

namespace Hex.Dawn;

// MCP tools for Jupyter notebooks (hex_notebook*), delegated to Hex.Module.Notebooks when loaded.
internal sealed partial class DawnScene
{
    private const float MCP_RUN_PATIENCE = 600.0f;

    private IEnumerable<HexMcpTool> NotebookTools() =>
    [
        new(new McpTool("hex_notebook", "Notebook cells",
            "Read the Jupyter notebook on screen as its cells, each with its number (1 is the first), kind, run count, source and outputs (text, errors, pictures as their size). Say path, or open one first with hex_open.",
            McpSchema.Object([
                ("path", McpSchema.String("The notebook, inside the workspace or whole, opened first. The one on screen without it.")),
                ("cells", McpSchema.String("Which cells, \"all\" (the default), \"3\", \"2,5\" or \"2-4\".")),
                ("outputs", McpSchema.Flag("Include the outputs, true by default."))]), ReadOnly: true),
            args => RunNotebookMcpTool("hex_notebook", args)),

        new(new McpTool("hex_notebook_edit", "Edit notebook",
            "Change the notebook on screen. set writes a cell's source, insert puts a new cell before the numbered one (past the end to add it last), delete takes one out, kind makes one code, markdown or raw.",
            McpSchema.Object([
                ("path", McpSchema.String("The notebook, inside the workspace or whole, opened first. The one on screen without it.")),
                ("action", McpSchema.OneOf("What to do.", "set", "insert", "delete", "kind")),
                ("cell", McpSchema.Integer("The cell, 1 is the first.")),
                ("source", McpSchema.String("The source, for set and insert.")),
                ("kind", McpSchema.OneOf("The kind, for insert and kind, code by default.", "code", "markdown", "raw"))], "action", "cell")),
            args => RunNotebookMcpTool("hex_notebook_edit", args)),

        new(new McpTool("hex_notebook_run", "Run notebook cells",
            "Run cells of the notebook on screen in its kernel (started if it isn't up) and wait for them, then say what each came to. A cell that errors stops the ones after it, as in Jupyter.",
            McpSchema.Object([
                ("path", McpSchema.String("The notebook, inside the workspace or whole, opened first. The one on screen without it.")),
                ("cells", McpSchema.String("Which cells, \"all\", \"3\", \"2,5\" or \"2-4\".")),
                ("timeout", McpSchema.Number("Seconds to wait at the most, 120 by default."))], "cells")),
            args => RunNotebookMcpTool("hex_notebook_run", args), MCP_RUN_PATIENCE + 5.0f),

        new(new McpTool("hex_notebook_kernel", "Notebook kernel",
            "Interrupt what the notebook's kernel is running, restart it (what it knew is gone), or shut it down.",
            McpSchema.Object([
                ("action", McpSchema.OneOf("What to do.", "interrupt", "restart", "shutdown")),
                ("path", McpSchema.String("The notebook, inside the workspace or whole, opened first. The one on screen without it."))], "action")),
            args => RunNotebookMcpTool("hex_notebook_kernel", args)),

        new(new McpTool("hex_notebook_new", "New notebook",
            "Make a Jupyter notebook at a path (an empty code cell, a kernel of the language said, python by default) and open it. An existing file is opened instead, never written over.",
            McpSchema.Object([
                ("path", McpSchema.String("Where, inside the workspace or whole. .ipynb is added when it hasn't got it.")),
                ("language", McpSchema.String("The kernel's language, python by default."))], "path")),
            args => RunNotebookMcpTool("hex_notebook_new", args))
    ];

    private IEnumerable<McpToolResult?> RunNotebookMcpTool(string toolName, JsonObject arguments)
    {
        if (notebooks is null || !notebooks.TryHandleMcpTool(toolName, arguments, out IEnumerable<McpToolResult?> result))
        {
            yield return McpToolResult.Error("The Notebooks module is disabled or unavailable.");
            yield break;
        }

        foreach (McpToolResult? step in result)
            yield return step;
    }
}
