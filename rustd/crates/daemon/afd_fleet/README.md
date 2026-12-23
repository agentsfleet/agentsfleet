# afd_fleet

Fleet runs, turn settlement and storage.

[Report settlement](src/run/report/mod.rs) reserves file metadata in one database call. The [transfer handler](src/upload/artifact/mod.rs) checks the runner and committed fence.

[Delivery](src/upload/artifact/multipart.rs) uses the checkpoint storage client and one object per file. Small files use a create-only PUT. Larger files resume a native multipart upload using the receipts saved on the artifact. No database connection spans bucket I/O. The final SHA-256 must match the manifest before the file becomes readable.

[Downloads](src/upload/artifact/reader.rs) stream a single GET and verify each part before releasing it. A range reads only the parts it touches.
