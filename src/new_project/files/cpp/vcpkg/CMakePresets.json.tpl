{
  "version": 6,
  "configurePresets": [
    {
      "name": "default",
      "binaryDir": "${sourceDir}/build",
      "toolchainFile": "$env{VCPKG_ROOT}/scripts/buildsystems/vcpkg.cmake",
      "cacheVariables": { "CMAKE_BUILD_TYPE": "Debug" }
    }
  ],
  "buildPresets": [{ "name": "default", "configurePreset": "default", "configuration": "Debug" }],
  "testPresets": [
    { "name": "default", "configurePreset": "default", "configuration": "Debug", "output": { "outputOnFailure": true } }
  ]
}
