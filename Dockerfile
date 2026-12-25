# The Callio server. See deploy/README.md.
FROM rust:1-slim-trixie AS build
RUN apt-get update && apt-get install -y --no-install-recommends cmake g++ make
WORKDIR /src
COPY . .
# The caches keep what did not change between builds.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p callio-server \
    && cp target/release/callio-server /callio-server \
    && mkdir /data

FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=build /callio-server /usr/local/bin/callio-server
# A new volume takes over the owner of this directory.
COPY --from=build --chown=nonroot:nonroot /data /data
# Plain text in the logs.
ENV NO_COLOR=1
VOLUME /data
EXPOSE 7340/udp
ENTRYPOINT ["callio-server"]
CMD ["0.0.0.0:7340", "/data"]
