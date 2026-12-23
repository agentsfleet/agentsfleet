# afd_http

Shared authorization, route metadata and HTTP response handling.

The [fleet route table](src/route/fleet.rs) assigns read access to attachment downloads and write access to transfer controls. Keep the method-specific scopes here when changing a handler.
