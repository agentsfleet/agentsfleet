# afd_gateway

Runner connections and assignment delivery.

[Unsent assignments](src/connection/unframed.rs) can settle without a runner. Their synthetic reports carry no generated files. Only a completed chat with a runner snapshot can reserve file delivery.
