"Helpers for main.zil. The name is in lower case on disk and asked for in
 upper case, the way Infocom's own source does it."

<DEFMAC SQUARE ('X) <FORM * .X .X>>

<DEFINE SUM-TO (N)
    <COND (<0? .N> 0)
          (T <+ .N <SUM-TO <- .N 1>>>)>>
