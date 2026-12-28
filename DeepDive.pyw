# Double-click to open DeepDive.
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from deepdive.app import main

main()
