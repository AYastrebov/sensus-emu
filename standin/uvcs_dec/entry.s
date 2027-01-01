@ entry.s : the library's entry point. Windows CE enters it in ARM state; it has nothing to do and says "loaded".
    .syntax unified
    .text
    .globl standin_entry
    .p2align 2
standin_entry:
    .word 0xE92D4010        @ push {r4, lr}   (the kit's ihu-cefix.py knows an ARM entry by this word)
    .word 0xE3A00001        @ mov  r0, #1
    .word 0xE8BD8010        @ pop  {r4, pc}
