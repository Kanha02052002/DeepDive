The first ready-made DeepDive: no Git, no Rust, nothing to build. The small model, llama.cpp and the voices are included, so after the download it works without the internet.

**To start**
1. Download `DeepDive-windows.zip` below (about 1.3 GB), right-click it and choose **Extract All**.
2. Open `deepdive-app.exe` in the new folder. Windows may say "Windows protected your PC", because DeepDive is not signed yet: choose **More info**, then **Run anyway**.
3. Press **Ctrl+Shift+Space** and type `how much space is left`.
4. For whole tasks, open Settings, Models and set **Planning and answering** to **Included with DeepDive**.

`START-HERE.txt` in the folder has the same steps, and how to remove DeepDive.

**Good to know**
- Tested on Windows 11 with 16 GB of memory and a 4 GB graphics card (GTX 1650). Less than that is untested.
- It starts in **Preview**, which changes nothing. Choose **Live** when you want it to really act.
- With the small model it finished 21 of 36 whole tasks in our own test. [What works and what doesn't](https://kanha02052002.github.io/DeepDive/#bench)
- If the model or the voices do not start, install [Microsoft's Visual C++ runtime](https://aka.ms/vs/17/release/vc_redist.x64.exe). We have not tried DeepDive on a PC without it.
- This zip was built by GitHub from the public code, and every included download is checked against a fixed checksum (`tools/package.ps1`).
