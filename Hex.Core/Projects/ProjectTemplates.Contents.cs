namespace Hex.Core.Projects;

internal static partial class ProjectTemplates
{
    /// <summary>
    /// A project's solution, which the Solution view and csharp-ls both want, written as a file rather than made with
    /// <c>dotnet new sln</c> and <c>dotnet sln add</c>: the adding once came back saying nothing was wrong having added
    /// nothing, and a solution with no project in it leaves the language server with nothing to complete from. An
    /// .slnx with one project is these three lines, and written this way it has only the project, not the engine's
    /// projects it refers to as well.
    /// </summary>
    private static (string, string) Solution(string name) =>
        ($"{name}.slnx", $"<Solution>\n  <Project Path=\"{System.Security.SecurityElement.Escape(name)}.csproj\" />\n</Solution>\n");

    private static List<(string, string)> Python(string name)
    {
        string module = Module(name);
        return
        [
            ("pyproject.toml", $$"""
                [project]
                name = "{{name}}"
                version = "0.1.0"
                requires-python = ">=3.10"
                dependencies = []

                [project.scripts]
                {{name}} = "{{module}}.__main__:main"

                [build-system]
                requires = ["setuptools>=68"]
                build-backend = "setuptools.build_meta"

                [tool.setuptools.packages.find]
                where = ["src"]

                [tool.pyright]
                include = ["src"]
                venvPath = "."
                venv = ".venv"

                """),
            ($"src/{module}/__init__.py", string.Empty),
            ($"src/{module}/__main__.py", $$"""
                def main() -> None:
                    print("Hello from {{name}}!")


                if __name__ == "__main__":
                    main()

                """),
            ("README.md", $"# {name}\n"),
            (".gitignore", ".venv/\n__pycache__/\n*.egg-info/\ndist/\nbuild/\n")
        ];
    }

    private static List<(string, string)> Java(string name)
    {
        string package = Package(name);
        return
        [
            ("pom.xml", $$"""
                <?xml version="1.0" encoding="UTF-8"?>
                <project xmlns="http://maven.apache.org/POM/4.0.0"
                         xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
                         xsi:schemaLocation="http://maven.apache.org/POM/4.0.0 https://maven.apache.org/xsd/maven-4.0.0.xsd">
                    <modelVersion>4.0.0</modelVersion>

                    <groupId>{{package}}</groupId>
                    <artifactId>{{name}}</artifactId>
                    <version>0.1.0</version>
                    <packaging>jar</packaging>

                    <properties>
                        <maven.compiler.release>21</maven.compiler.release>
                        <project.build.sourceEncoding>UTF-8</project.build.sourceEncoding>
                        <exec.mainClass>{{package}}.App</exec.mainClass>
                    </properties>
                </project>

                """),
            ($"src/main/java/{package}/App.java", $$"""
                package {{package}};

                public class App {
                    public static void main(String[] args) {
                        System.out.println("Hello from {{name}}!");
                    }
                }

                """),
            (".gitignore", "target/\n.classpath\n.project\n.settings/\n"),
        ];
    }

    private static List<(string, string)> Cpp(string name) =>
    [
        // compile_commands.json is what clangd reads a CMake project's flags out of
        ("CMakeLists.txt", $$"""
            cmake_minimum_required(VERSION 3.20)
            project({{Lowered(name, '_')}} LANGUAGES CXX)

            set(CMAKE_CXX_STANDARD 20)
            set(CMAKE_CXX_STANDARD_REQUIRED ON)
            set(CMAKE_EXPORT_COMPILE_COMMANDS ON)

            add_executable({{name}} src/main.cpp)

            """),
        ("src/main.cpp", $$"""
            #include <iostream>

            int main()
            {
                std::cout << "Hello from {{name}}!\n";
                return 0;
            }

            """),
        (".gitignore", "build/\nout/\n.cache/\n")
    ];

    private static List<(string, string)> Rust(string name) =>
    [
        ("Cargo.toml", $$"""
            [package]
            name = "{{Lowered(name, '-')}}"
            version = "0.1.0"
            edition = "2021"

            [dependencies]

            """),
        ("src/main.rs", $$"""
            fn main() {
                println!("Hello from {{name}}!");
            }

            """),
        (".gitignore", "/target\n")
    ];

    private static List<(string, string)> Go(string name) =>
    [
        ("go.mod", $"module {Lowered(name, '-')}\n\ngo 1.22\n"),
        ("main.go", $$"""
            package main

            import "fmt"

            func main() {
            	fmt.Println("Hello from {{name}}!")
            }

            """)
    ];

    private static List<(string, string)> TypeScript(string name) =>
    [
        ("package.json", $$"""
            {
              "name": "{{Lowered(name, '-')}}",
              "version": "0.1.0",
              "private": true,
              "type": "module",
              "scripts": {
                "build": "tsc",
                "start": "node dist/index.js"
              },
              "devDependencies": {
                "typescript": "^5.6.0"
              }
            }

            """),
        ("tsconfig.json", """
            {
              "compilerOptions": {
                "target": "ES2022",
                "module": "NodeNext",
                "moduleResolution": "NodeNext",
                "outDir": "dist",
                "rootDir": "src",
                "strict": true,
                "esModuleInterop": true,
                "skipLibCheck": true
              },
              "include": ["src"]
            }

            """),
        ("src/index.ts", $$"""
            const name: string = "{{name}}";
            console.log(`Hello from ${name}!`);

            """),
        (".gitignore", "node_modules/\ndist/\n")
    ];

    /// <summary>Where the engine is on GitHub, cloned into a Horizon game that has no checkout of it to point at.</summary>
    public const string HORIZON_REPOSITORY = "https://github.com/bogzxo/horizon";

    /// <summary>
    /// A checkout of the Horizon engine on this machine, the folder with Horizon/Horizon.csproj in it with a separator on
    /// the end, null for none. HORIZON_ROOT says where when it's set, otherwise it's the folder over the one Hex runs
    /// from, a Hex built in the workspace of the engine and Hex together finding the workspace's engine.
    /// </summary>
    public static string? HorizonEngine()
    {
        static string? Engine(string folder) =>
            File.Exists(Path.Combine(folder, "Horizon", "Horizon.csproj")) ? Path.TrimEndingDirectorySeparator(Path.GetFullPath(folder)) + Path.DirectorySeparatorChar : null;

        if (Environment.GetEnvironmentVariable("HORIZON_ROOT") is { Length: > 0 } said && Engine(said) is { } named)
            return named;

        for (DirectoryInfo? at = new(AppContext.BaseDirectory); at is not null; at = at.Parent)
        {
            if (Engine(Path.Combine(at.FullName, "horizon")) is { } beside)
                return beside;
        }

        return null;
    }

    /// <summary>The name as a C# namespace, what isn't a letter, digit or dot an underscore and no part starting with a digit.</summary>
    public static string Namespace(string name) => string.Join('.', name.Split('.').Select(part =>
    {
        string made = part.Length > 0 ? new string([.. part.Select(c => char.IsAsciiLetterOrDigit(c) ? c : '_')]) : "_";
        return char.IsAsciiDigit(made[0]) ? "_" + made : made;
    }));

    /// <summary>The version of the engine's NuGet packages a new Horizon game is made with.</summary>
    public const string HORIZON_PACKAGES = "1.5.0";

    // A Horizon game on the engine's NuGet packages (bogzxo.Horizon.*), which bring its shaders, fonts and UI skins next to
    // the program as it's built, and a scene of one line of text. No checkout of the engine is needed anywhere
    private static List<(string, string)> HorizonGame(string name)
    {
        string space = Namespace(name);
        return
        [
            ($"{name}.csproj", $$"""
                <Project Sdk="Microsoft.NET.Sdk">

                  <PropertyGroup>
                    <OutputType>Exe</OutputType>
                    <TargetFramework>net11.0</TargetFramework>
                    <ImplicitUsings>enable</ImplicitUsings>
                    <Nullable>enable</Nullable>
                    <RootNamespace>{{space}}</RootNamespace>
                  </PropertyGroup>

                  <ItemGroup>
                    <PackageReference Include="bogzxo.Horizon.Engine" Version="{{HORIZON_PACKAGES}}" />
                    <PackageReference Include="bogzxo.Horizon.Platform.Desktop" Version="{{HORIZON_PACKAGES}}" />
                    <PackageReference Include="bogzxo.Horizon.UI" Version="{{HORIZON_PACKAGES}}" />
                  </ItemGroup>

                </Project>

                """),
            ("Program.cs", $$"""
                using Horizon.Core;
                using Horizon.Engine;

                using {{space}};

                // The engine's skins and shaders are next to the exe, and dotnet run starts it in the project's folder
                Directory.SetCurrentDirectory(AppContext.BaseDirectory);

                // A desktop window, said before the engine is made
                Horizon.Platform.Desktop.DesktopPlatform.Install();

                using var engine = new GameEngine(WindowManagerConfiguration.Default1600x900 with { WindowTitle = "{{name}}" });
                engine.Run<MainScene>();

                """),
            ("MainScene.cs", $$"""
                using System.Numerics;

                using Horizon.Engine;
                using Horizon.Rendering;
                using Horizon.UI;
                using Horizon.UI.Components;

                namespace {{space}};

                /// <summary>The first scene, a line of text in the middle of the window. Your game starts here.</summary>
                public sealed class MainScene : Scene
                {
                    public override void Initialize()
                    {
                        Engine.Graphics.ClearColor = new Vector4(0.09f, 0.1f, 0.14f, 1.0f);

                        // A UI the size of the window, and a label in the middle of it
                        UICompositor ui = AddComponent(UICompositor.ForScreen());
                        UIModule screen = ui.CreateModule();
                        screen.AddComponent(new Label("Goodbye, sunshine!") { Anchor = Origin.Center, Pivot = Origin.Center, TextScale = 0.45f });

                        base.Initialize();
                    }
                }

                """),
            (".gitignore", "bin/\nobj/\n.vs/\n*.user\n")
        ];
    }

    private static List<(string, string)> D(string name) =>
    [
        ("dub.json", $$"""
            {
                "name": "{{Lowered(name, '-')}}",
                "targetType": "executable"
            }

            """),
        ("source/app.d", $$"""
            import std.stdio;

            void main()
            {
                writeln("Hello from {{name}}!");
            }

            """),
        (".gitignore", ".dub/\n*.exe\n*.o\n*.obj\n")
    ];
}
