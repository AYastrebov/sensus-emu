# The two libraries every app needs

`IVIExtension.dll`, through which every sideloaded app talks to the unit's launcher, imports `Qt5Cored.dll` (the
debug build of Qt 5.1's core) and `msvcr90d.dll` (Microsoft's debug C runtime). No eMMC dump has them. Put both
files here; `ihu` copies them onto every hard disk it makes (`\HDD3\Qt\Essential`). A disk that was made before
they were here gets them with `./ihu essential`, while the unit is off.

They are not in this repository: Qt's library is LGPL and Microsoft's debug runtime is not redistributable.
`IHU_LIBS` names another folder that has them.

Without them the tool builds two small stand-ins of ours when it makes a disk. That needs clang and lld, the SDK
(`IHU_KIT`) and your unit's own `IVIExtension.dll`, named in `IHU_IVIEXTENSION` (it lies in the Qt programs'
folder of the unit's storage). The stand-ins were enough for `./ihu check` and a QML app; with neither, `./ihu check`
fails one of its 54 points and no sideloaded app reaches the launcher.
