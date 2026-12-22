# The emulator alone: its vendors and libraries are in the binary, a site is mounted at /app.
FROM docker.io/library/rust:1.100.1-alpine AS build
WORKDIR /src
COPY . .
RUN cargo build --locked --release -p plc-emu

FROM docker.io/library/alpine:3.24
COPY --from=build /src/target/release/plc-emu /usr/local/bin/
USER 1000:1000
WORKDIR /app
ENTRYPOINT ["plc-emu"]
