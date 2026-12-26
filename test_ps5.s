.intel_syntax noprefix
.global _start
_start:
    mov rax, 4
    mov rdi, 1
    lea rsi, [rip + msg]
    mov rdx, 27
    syscall

    mov rax, 1
    mov rdi, 42
    syscall
msg:
    .ascii "Hello from PS5 guest code!\n"
