[build-system]
requires = ["hatchling"]
build-backend = "hatchling.build"

[project]
name = "{{kebab}}"
version = "0.1.0"
description = "What it is for, in one line."
readme = "README.md"
requires-python = ">={{tool_version}}"
dependencies = []

[tool.hatch.build.targets.wheel]
packages = ["{{ident}}"]
