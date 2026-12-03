"""Copy committed test inputs without touching an active checkout."""

import subprocess
import tarfile


def archive_sources(repository, revision, destination, paths=()):
    with subprocess.Popen(["git", "-C", repository, "archive", revision, "--", *paths],
                          stdout=subprocess.PIPE) as source:
        with tarfile.open(fileobj=source.stdout, mode="r|") as bundle:
            bundle.extractall(destination, filter="data")
        if source.wait() != 0:
            raise RuntimeError(f"Could not copy committed sources from {repository.name} {revision}")
