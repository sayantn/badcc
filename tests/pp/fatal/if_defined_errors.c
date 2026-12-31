// Batches Pass 2 `defined` errors before `abort_on_error` in `eval_if_line`
#if defined(123) && defined(X Y) && defined 123 && defined(X
#endif
