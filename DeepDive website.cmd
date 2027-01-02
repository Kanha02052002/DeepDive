@echo off
rem Shows the DeepDive website at http://127.0.0.1:4173 (this computer only). Close this window to stop it.
start "" http://127.0.0.1:4173
python -m http.server 4173 --bind 127.0.0.1 --directory "%~dp0site"
