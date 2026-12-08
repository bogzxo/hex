using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

// Stand-in previews for templates and included layouts inside a HexDocument.
internal sealed partial class HexDocument
{
    /// <summary>
    /// Shows every container that names a template with as many items made from it as it asks to be previewed
    /// with, in place of the ones that were shown before.
    /// </summary>
    /// <returns>What was wrong with a template, null if nothing was.</returns>
    public string? RefreshPreviews()
    {
        foreach (var preview in previews)
            preview.Parent?.Remove(preview);
        previews.Clear();

        string directory = (Path ?? builtFrom) is { Length: > 0 } from
            ? System.IO.Path.GetDirectoryName(System.IO.Path.GetFullPath(from)) ?? string.Empty
            : FallbackDirectory;

        string? problem = null;
        foreach (var (component, _) in Walk().ToArray())
        {
            if (component is Include include)
                problem = FillInclude(include, directory) ?? problem;
            else if (component is Panel { Template.Length: > 0, PreviewCount: > 0 } container)
                problem = FillPreview(container, directory, 0) ?? problem;
        }

        return problem;
    }

    // What an include builds is shown and not edited, stand-ins the way a template's items are, the file it names is
    // edited on its own
    private string? FillInclude(Include include, string directory)
    {
        for (int i = include.Children.Count - 1; i >= 0; i--)
            include.Remove(include.Children[i]);

        if (include.File.Length == 0)
            return null;

        string file = System.IO.Path.Combine(directory, include.File);
        if (!File.Exists(file))
            return $"the included '{include.File}' isn't next to the layout";

        string? problem = null;
        try
        {
            UILayout inner = UILayout.Load(Module, file, include);
            foreach (var root in inner.Roots)
                previews.Add(root);

            // What the included file fills in from templates is shown filled too, the way its own designer would
            string innerDirectory = System.IO.Path.GetDirectoryName(file) ?? string.Empty;
            foreach (var part in inner.Parts.Values)
            {
                if (part is Panel { Template.Length: > 0, PreviewCount: > 0 } nested && inner.OwnerOf(nested) == inner)
                    problem = FillPreview(nested, innerDirectory, 1) ?? problem;
            }
        }
        catch (Exception e)
        {
            return e.Message;
        }

        return problem;
    }

    /// <summary>Whether a component is inside of an include, part of another file.</summary>
    public static bool InsideInclude(UIComponent component)
    {
        for (UIComponent? at = component.Parent; at is not null; at = at.Parent)
        {
            if (at is Include)
                return true;
        }

        return false;
    }

    private string? FillPreview(Panel container, string directory, int depth)
    {
        string file = System.IO.Path.Combine(directory, container.Template);
        if (!File.Exists(file))
            return $"the template '{container.Template}' isn't next to the layout";

        for (int i = 0; i < Math.Min(container.PreviewCount, MAX_PREVIEW); i++)
        {
            UILayout item;
            try
            {
                // One after the other if the container says so, the way a program filling it would have them
                item = UILayout.Load(Module, file, container, i * container.Stagger);
            }
            catch (Exception e)
            {
                return e.Message;
            }

            foreach (var root in item.Roots)
            {
                // Only the top of an item is noted, what is inside of it goes wherever it goes
                if (depth == 0)
                    previews.Add(root);
            }

            // An item can have containers of its own to fill, but a template that names itself would never end
            if (depth >= 2)
                continue;

            string itemDirectory = System.IO.Path.GetDirectoryName(file) ?? string.Empty;
            foreach (var part in item.Parts.Values)
            {
                if (part is Panel { Template.Length: > 0, PreviewCount: > 0 } nested)
                    FillPreview(nested, itemDirectory, depth + 1);
            }
        }

        return null;
    }
}
