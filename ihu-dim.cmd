@echo off
rem ihu-dim.cmd : what `ihu-dim` (a shell script) is on Linux and a Mac: builds the driver display's program when a source is newer, then runs it.
rem .\ihu-dim window    (from cmd or PowerShell; docs\windows.md)
setlocal
set "IHU_ROOT=%~dp0"
set "IHU_ROOT=%IHU_ROOT:~0,-1%"
set "IHU_EXE=%IHU_ROOT%\dim\target\release\ihu-dim.exe"
rem a release package has the program but not cargo's notes of a build: there it is used as it is
if exist "%IHU_EXE%" if not exist "%IHU_ROOT%\dim\target\release\.fingerprint" goto run
where /q cargo
if errorlevel 1 (
  if exist "%IHU_EXE%" goto run
  echo ihu-dim: not built yet, and there is no cargo to build it: install Rust, or take a release package 1>&2
  exit /b 2
)
cargo build --release --quiet --manifest-path "%IHU_ROOT%\dim\Cargo.toml" 1>&2 || exit /b 2
:run
rem ihu.env (not in git): NAME=value lines, where things outside this folder are, e.g. IHU_KIT, IHU_MSYS2
if exist "%IHU_ROOT%\ihu.env" for /f "usebackq eol=# tokens=1* delims==" %%a in ("%IHU_ROOT%\ihu.env") do set "%%a=%%b"
rem unzip, for a .zip of update files
if not defined IHU_MSYS2 if exist "%IHU_ROOT%\runtime" set "IHU_MSYS2=%IHU_ROOT%\runtime"
if not defined IHU_MSYS2 set "IHU_MSYS2=C:\msys64"
set "PATH=%PATH%;%IHU_MSYS2%\usr\bin"
"%IHU_EXE%" %*
exit /b %errorlevel%
