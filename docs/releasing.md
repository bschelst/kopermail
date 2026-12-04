# Releasing

Push a tag and the release builds itself:

```sh
git tag v0.4.0
git push origin v0.4.0
```

The workflow builds every platform, writes the notes from the `feat:` and `fix:` commits since
the last release, and publishes them. A tag with a `-` in it (`v0.4.0-rc.1`) becomes a
pre-release.

