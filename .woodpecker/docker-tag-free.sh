USAGE="<script> <subdirectory> <docker image name> # Checks whether a docker image named \`pazufa/<docker image name>:<tag>\` where <tag> is the version number of the cargo.toml of that subdir is still available"

if [ $# -ne 2 ]; then
    echo "$USAGE"
    exit 1
fi

SUBDIR=$1
IMAGE_NAME=$2

VERSION=$(grep '^version' "$SUBDIR/Cargo.toml" | head -1 | sed 's/version = "//;s/"//')

if [ -z "$VERSION" ]; then
    echo "Could not read a version from $SUBDIR/Cargo.toml"
    exit 2
fi

# without -f, curl prints 000 if the request itself failed (DNS, timeout, ...)
STATUS=$(curl -s -o /dev/null -w "%{http_code}" "https://hub.docker.com/v2/repositories/pazufa/$IMAGE_NAME/tags/$VERSION/")

# only a definite answer from Docker Hub counts: 404 means free, 200 means taken.
# Anything else (000, 429, 5xx, ...) is an error and must not be read as "free".
case "$STATUS" in
    200)
        echo "Tag pazufa/$IMAGE_NAME:$VERSION already exists"
        exit 1
        ;;
    404)
        echo "Tag pazufa/$IMAGE_NAME:$VERSION does not yet exist"
        exit 0
        ;;
    *)
        echo "Could not check tag pazufa/$IMAGE_NAME:$VERSION (HTTP status: $STATUS)"
        exit 2
        ;;
esac
