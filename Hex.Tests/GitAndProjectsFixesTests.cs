using Hex.Core;
using Hex.Core.Git;
using Hex.Core.Projects;

namespace Hex.Tests;

[Trait("Category", "Integration")]
public sealed class GitAndProjectsFixesTests : IDisposable
{
    private readonly string root = Path.Combine(Path.GetTempPath(), "hex-fixes-" + Guid.NewGuid().ToString("N"));

    public GitAndProjectsFixesTests() => Directory.CreateDirectory(root);

    public void Dispose()
    {
        try
        {
            foreach (string file in Directory.EnumerateFiles(root, "*", SearchOption.AllDirectories))
                File.SetAttributes(file, FileAttributes.Normal);
            Directory.Delete(root, recursive: true);
        }
        catch (IOException) { }
        catch (UnauthorizedAccessException) { }
    }

    private string At(string relative) => Path.GetFullPath(Path.Combine(root, relative));

    private void InitRealRepo()
    {
        Git("init", "-q", "-b", "main");
        Git("config", "user.name", "Tester");
        Git("config", "user.email", "tester@example.com");
        Git("config", "core.autocrlf", "false");
        File.WriteAllText(At("init.txt"), "base\n");
        Git("add", "init.txt");
        Git("commit", "-q", "-m", "Initial");
    }

    private void Git(params string[] arguments)
    {
        GitResult result = GitProcess.Run(root, arguments);
        Assert.True(result.Ok, $"git {string.Join(' ', arguments)} failed: {result.Why}");
    }

    [Fact]
    public void GitRepository_refuses_leading_dash_refs_before_invoking_git()
    {
        if (!GitProcess.Installed)
            return;

        InitRealRepo();
        GitRepository repo = GitRepository.Find(root)!;

        Assert.NotNull(repo.Switch(new GitBranch("--detach", Remote: false, Current: false, Upstream: null, When: "", Subject: "")));
        Assert.NotNull(repo.CreateBranch("-orphan"));
        Assert.NotNull(repo.Push("--delete", hasUpstream: false));
        Assert.NotNull(repo.MergeBranch("--squash"));
        Assert.NotNull(repo.RebaseOnto("--onto"));
        Assert.NotNull(repo.DeleteBranch("-D", force: false));
        Assert.NotNull(repo.RenameBranch("-m", "safe"));
        Assert.NotNull(repo.RenameBranch("main", "-bad"));
        Assert.NotNull(repo.CreateTag("-a"));
        Assert.NotNull(repo.DeleteTag("-d"));
        Assert.NotNull(repo.CherryPick("--abort"));
        Assert.NotNull(repo.Revert("--abort"));
        Assert.Empty(repo.Log("--all"));
        Assert.Null(repo.AtCommit(At("init.txt"), "--help"));
        Assert.Null(repo.AtCommitPath("init.txt", "-n"));
        Assert.Null(repo.CreateBranch("safe-branch"));
        Assert.Equal("safe-branch", repo.Status()!.Branch);
    }

    [Fact]
    public void StageText_stages_paths_containing_commas_without_touching_working_tree()
    {
        if (!GitProcess.Installed)
            return;

        InitRealRepo();
        GitRepository repo = GitRepository.Find(root)!;

        string commaFile = At("sub/a,b,c.txt");
        Directory.CreateDirectory(Path.GetDirectoryName(commaFile)!);
        File.WriteAllText(commaFile, "working tree content\n");

        Assert.Null(repo.StageText(commaFile, "staged only content\n"));
        Assert.Equal("working tree content\n", File.ReadAllText(commaFile));
        Assert.Equal("staged only content\n", repo.Staged(commaFile)!.Replace("\r\n", "\n"));

        GitStatus status = repo.Status()!;
        GitFileState state = status.StateOf(commaFile);
        Assert.Equal(GitChange.Added, state.Change);
        Assert.True(state.Staged);
        Assert.True(state.Unstaged);
    }

    [Theory]
    [InlineData("dotnet run --project -c Release")]
    [InlineData("dotnet run -p --launch-profile Web")]
    [InlineData("dotnet run -c --project App.csproj")]
    [InlineData("dotnet run --configuration -p App.csproj")]
    [InlineData("dotnet run --launch-profile -c Release")]
    [InlineData("dotnet run -lp -v q")]
    [InlineData("dotnet run --project")]
    [InlineData("dotnet run -c")]
    [InlineData("dotnet run --launch-profile")]
    public void DotnetRunLine_rejects_leading_dash_or_missing_option_values(string command)
    {
        File.WriteAllText(At("App.csproj"), "<Project Sdk=\"Microsoft.NET.Sdk\" />");
        Assert.Null(DotnetRunLine.Of(command, root));
    }

    [Fact]
    public void DotnetTests_Find_does_not_bleed_test_attribute_from_property_or_class_onto_next_method()
    {
        const string source = """
            namespace Demo;

            public class Mixed
            {
                [Fact]
                public int AutoProp { get; set; }

                public void AfterAutoProp() { }

                [Test]
                public int ArrowProp => 42;

                public void AfterArrowProp() { }

                [Fact]
                private int field = 1;

                public void AfterField() { }

                [Theory]
                [InlineData(new[] { 1, 2 })]
                public void RealTheory(int[] xs) { }

                [Fact]
                public void RealFact() { }
            }
            """;

        List<DotnetTest> found = DotnetTests.Find("p.csproj", "Mixed.cs", source);
        Assert.Equal(["Demo.Mixed.RealTheory", "Demo.Mixed.RealFact"], found.Select(t => t.FullName));
        Assert.Equal(1, found[0].Cases);
    }

    [Fact]
    public void DotnetTests_CodeOnly_skips_comments_inside_interpolated_string_holes()
    {
        const string source = """
            namespace Demo;

            public class Holder
            {
                private string s = $"{
                    // closing } inside line comment
                    /* closing } inside block comment */
                    "class Fake { [Fact] public void Ghost() { } }"
                }";

                [Fact]
                public void RealTest() { }
            }
            """;

        List<DotnetTest> found = DotnetTests.Find("p.csproj", "Holder.cs", source);
        Assert.Equal(["Demo.Holder.RealTest"], found.Select(t => t.FullName));
    }

    [Fact]
    public void Project_detectors_ignore_xml_comments_and_accept_single_quotes()
    {
        string commentedSdk = At("Legacy.csproj");
        File.WriteAllText(commentedSdk, "<!-- <Project Sdk=\"Microsoft.NET.Sdk\"> -->\n<Project ToolsVersion=\"15.0\" />");
        Assert.False(DotnetProjects.IsSdkProject(commentedSdk));

        string singleQuotedImportSdk = At("SingleQuoted.csproj");
        File.WriteAllText(singleQuotedImportSdk, "<Project><Import Project='Sdk.props' Sdk='Microsoft.NET.Sdk' /></Project>");
        Assert.True(DotnetProjects.IsSdkProject(singleQuotedImportSdk));

        Assert.False(DotnetTests.IsTestProject("<!-- <PackageReference Include=\"xunit\" Version=\"2.9.3\" /> -->"));
        Assert.True(DotnetTests.IsTestProject("<PackageReference Include='xunit' Version='2.9.3' />"));

        string commentedTestSdk = At("CommentedTests.csproj");
        File.WriteAllText(commentedTestSdk, "<Project Sdk='Microsoft.NET.Sdk'><!-- Microsoft.NET.Test.Sdk --></Project>");
        Assert.False(DotnetSolutions.IsTests(commentedTestSdk));
    }

    [Fact]
    public void ProjectXml_matches_close_tags_case_insensitively_and_handles_doctype_internal_subset()
    {
        const string xml = """
            <?xml version="1.0"?>
            <!DOCTYPE Project [
              <!ENTITY arrow ">">
              <!ELEMENT Project ANY>
            ]>
            <Project Sdk="Microsoft.NET.Sdk">
              <ItemGroup>
                <None Include="a.txt" />
              </itemgroup>
            </project>
            """;

        ProjectXmlElement? parsed = ProjectXml.Read(xml);
        Assert.NotNull(parsed);
        Assert.Equal("Project", parsed.Name);
        ProjectXmlElement group = Assert.Single(parsed.Children);
        Assert.Equal("ItemGroup", group.Name);
        Assert.Equal("a.txt", group.Child("None")?.Attribute("Include")?.Value);
    }

    [Fact]
    public void GitStatus_Parse_reads_v2_and_v1_records_and_folder_states_accurately()
    {
        string v2 = string.Join('\0',
            "# branch.oid abcdef0123456789abcdef0123456789abcdef01",
            "# branch.head feat/split",
            "# branch.upstream origin/feat/split",
            "# branch.ab +4 -1",
            "1 M. N... 100644 100644 100644 aaa bbb src/a.cs",
            "2 R. N... 100644 100644 100644 ccc ccc R100 src/new.cs",
            "src/old.cs",
            "? subrepo/",
            "! out/",
            string.Empty);

        GitStatus status = GitStatus.Parse(root, v2);
        Assert.Equal("feat/split", status.Branch);
        Assert.Equal("origin/feat/split", status.Upstream);
        Assert.Equal((4, 1), (status.Ahead, status.Behind));
        Assert.Equal(new GitFileState(GitChange.Modified, true, false), status.StateOf(At("src/a.cs")));
        Assert.Equal(new GitFileState(GitChange.Renamed, true, false, At("src/old.cs")), status.StateOf(At("src/new.cs")));
        Assert.Equal(new GitFileState(GitChange.Untracked, false, true, Submodule: GitSubmodule.Nested), status.StateOf(At("subrepo")));
        Assert.Equal(GitChange.Ignored, status.FolderChange(At("out")));
        Assert.Equal(GitChange.Ignored, status.StateOf(At("out/app.dll")).Change);
        Assert.Equal(GitChange.Modified, status.FolderChange(At("src")));
    }
}
